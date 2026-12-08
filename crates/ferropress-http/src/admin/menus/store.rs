//! Menu store helpers shared by the operations: relation edges, item lookups, the slug
//! pre-check, the `target`/`meta` column codecs, the `Custom` URL guard, and the
//! settling `meta._rev` touch.

use ferropress_core::error::CoreError;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{LinkTarget, MENU_ITEM_TYPE, MENU_TYPE};

use crate::AppState;
use crate::admin::{AdminError, content_ops};
use crate::fields::str_field;

/// Whether an object's `status` scalar is exactly `"published"` (mirrors the serve
/// read path's publish gate).
pub(super) fn is_published(obj: &Object) -> bool {
    matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Published.as_str())
}

/// Bump a menu's `meta._rev` counter and persist it — a deliberate `Menu` Update that emits
/// a ChangeEvent the serve regen loop reloads the live `MenuHandle` on.
///
/// This exists because `link`/`unlink` are EVENTLESS on the store feed: the item↔menu and location↔menu
/// relationships are edges, so a save that only re-links (a location rebind) or whose final
/// mutation is a bare `link` (a pure item append) produces no trailing change event, and the
/// feed-driven reload — which is what keeps the invariant "a menu edit is reflected live" — would
/// never fire (or would fire on a create that races its own link). Writing a genuinely-new
/// `meta._rev` (monotonic, so the value always changes and the update always publishes) after all
/// link work is committed guarantees exactly one settling event. `meta` is otherwise untouched, so
/// this composes with any future flags stored there. Must be called UNDER `menu_lock`, last.
pub(super) async fn touch_menu(state: &AppState, menu: &Object) -> Result<(), AdminError> {
    // Guarantee an object so `_rev` always has a home (a legacy/corrupt non-object meta is
    // reset to a fresh object rather than erroring — the revision touch must never fail a save).
    let mut meta = match menu.get("meta") {
        Some(Value::Json(j)) if j.is_object() => j.clone(),
        _ => serde_json::json!({}),
    };
    let rev = menu_rev(menu) + 1;
    meta.as_object_mut()
        .expect("meta is an object by construction above")
        .insert("_rev".to_owned(), serde_json::Value::from(rev));
    let mut patch = FieldMap::new();
    patch.insert("meta".to_owned(), Value::Json(meta));
    state
        .store
        .update(&TypeName::from(MENU_TYPE), menu.id, patch)
        .await?;
    Ok(())
}

/// A menu's revision, `Menu.meta._rev` (0 before its first [`touch_menu`]): what
/// [`MenuDetail::rev`](super::model::MenuDetail::rev) reports and a whole-tree save's
/// conflict check compares.
pub(super) fn menu_rev(menu: &Object) -> i64 {
    match menu.get("meta") {
        Some(Value::Json(j)) => j
            .get("_rev")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0),
        _ => 0,
    }
}

/// Whether a menu carries the `auto_add_pages` flag (WP's "Automatically add new top-level
/// pages"). Reads `Menu.meta.auto_add_pages`; any absent/non-object meta → `false`.
pub(super) fn menu_auto_add(menu: &Object) -> bool {
    match menu.get("meta") {
        Some(Value::Json(j)) => j
            .get("auto_add_pages")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        _ => false,
    }
}

pub(super) fn menu_edge(item_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(MENU_ITEM_TYPE),
        id: item_id,
        field: "menu".to_owned(),
    }
}

pub(super) fn item_parent_edge(item_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(MENU_ITEM_TYPE),
        id: item_id,
        field: "parent".to_owned(),
    }
}

/// Delete a just-created item whose link to its menu or parent failed, so no orphan is
/// left, retiring its id (`ferropress_core::id_fence`). Best effort: a failure is logged,
/// and the caller reports the link failure that led here.
pub(super) async fn rollback_item(state: &AppState, id: ObjectId) {
    if let Err(e) =
        delete_retiring_id(state.store.as_ref(), &TypeName::from(MENU_ITEM_TYPE), id).await
    {
        tracing::error!(error = %e, item_id = id.0, "failed to roll back an orphan menu item");
    }
}

/// The ids of every item belonging to `menu_id` (via the `items` inverse edge).
pub(super) async fn menu_item_ids(
    state: &AppState,
    menu_id: ObjectId,
) -> Result<Vec<ObjectId>, AdminError> {
    let edge = Edge {
        type_name: TypeName::from(MENU_TYPE),
        id: menu_id,
        field: "items".to_owned(),
    };
    Ok(state
        .store
        .get_links(&edge)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// Whether any OTHER menu already holds `slug` (`exclude` is the caller's own id on
/// an update). `Menu.slug` is `@unique`, but the app pre-checks it — the house idiom
/// (see `content_ops::is_taken`) — so a collision is a clean 409, not an engine fault.
pub(super) async fn menu_slug_taken(
    state: &AppState,
    slug: &str,
    exclude: Option<ObjectId>,
) -> Result<bool, AdminError> {
    let rows = state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(MENU_TYPE),
            field: "slug".to_owned(),
            op: Compare::Eq,
            value: Value::String(slug.to_owned()),
            limit: Some(4),
        })
        .await?;
    Ok(rows.into_iter().any(|o| Some(o.id) != exclude))
}

/// Read an item's `meta.new_tab` flag (false when absent).
pub(super) fn item_new_tab(obj: &Object) -> bool {
    match obj.get("meta") {
        Some(Value::Json(j)) => j
            .get("new_tab")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        _ => false,
    }
}

/// Serialize a [`LinkTarget`] into the `target` `String` column (tagged JSON). A
/// `Custom` URL is normalized to its sanitized/trimmed form FIRST, so the STORED
/// value is the clean one AND this is a second, independent scheme-guard even if a
/// caller reached here without [`super::forest::validate_forest`].
pub(super) fn target_to_value(target: &LinkTarget) -> Result<Value, AdminError> {
    let normalized = match target {
        LinkTarget::Custom { url } => LinkTarget::Custom {
            url: sanitize_href(url)?,
        },
        other => other.clone(),
    };
    serde_json::to_string(&normalized)
        .map(Value::String)
        .map_err(|e| internal(&format!("serializing menu target: {e}")))
}

/// Parse an item object's `target` column back into a [`LinkTarget`] (`None` on a
/// corrupt/absent value).
pub(super) fn target_from_field(obj: &Object) -> Option<LinkTarget> {
    let raw = str_field(obj, "target")?;
    serde_json::from_str::<LinkTarget>(&raw).ok()
}

/// Resolve the slug for a new menu: an explicit slug (validated) or one derived from
/// the name. Errors if neither yields a usable single-segment slug.
pub(super) fn resolve_slug(explicit: Option<&str>, name: &str) -> Result<String, AdminError> {
    match explicit.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => content_ops::validate_slug(s),
        None => ferropress_core::slugify(name).ok_or_else(|| {
            AdminError::BadRequest(
                "could not derive a slug from the name; please provide a slug".to_owned(),
            )
        }),
    }
}

/// Validate a `Custom` link URL against the scheme allow-list, returning it trimmed
/// or a 400. The actual allow-list lives in [`ferropress_core::sanitize_href`] — THE
/// single source shared with the serve compose path (must-fix #6), so the write-time
/// verdict here and the render-time re-check there can never drift. This is the
/// write-time half of the two-layer XSS guard (render-time autoescape is the other).
pub(super) fn sanitize_href(raw: &str) -> Result<String, AdminError> {
    ferropress_core::sanitize_href(raw).ok_or_else(|| {
        AdminError::BadRequest(format!(
            "the URL {:?} is not an allowed link target",
            raw.trim()
        ))
    })
}

/// Shorthand for a 500 from an internal invariant violation (never author-facing).
pub(super) fn internal(msg: &str) -> AdminError {
    AdminError::Internal(CoreError::Store(msg.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_href_allows_safe_targets() {
        for ok in [
            "/about",
            "/",
            "#top",
            "?q=1",
            "about/team",
            "http://example.com",
            "https://example.com/x?y=1#z",
            "HTTPS://EXAMPLE.COM",
            "mailto:a@b.com",
            "tel:+15551234",
        ] {
            assert!(sanitize_href(ok).is_ok(), "expected {ok:?} to be allowed");
        }
    }

    #[test]
    fn sanitize_href_rejects_dangerous_targets() {
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "java\tscript:alert(1)",
            "data:text/html,<script>",
            "vbscript:msgbox",
            "file:///etc/passwd",
            "blob:https://x",
            "//evil.example.com",
            "/\\evil.example.com",
            "\\\\evil",
            "  ",
            "",
        ] {
            assert!(
                sanitize_href(bad).is_err(),
                "expected {bad:?} to be rejected"
            );
        }
    }

    #[test]
    fn target_json_round_trips_through_the_column() {
        for t in [
            LinkTarget::Page { id: 7 },
            LinkTarget::Post { id: 9 },
            LinkTarget::Term { id: 3 },
            LinkTarget::Custom {
                url: "/free-reads".to_owned(),
            },
        ] {
            let Ok(Value::String(s)) = target_to_value(&t) else {
                panic!("target must serialize to a String");
            };
            let mut fields = FieldMap::new();
            fields.insert("target".to_owned(), Value::String(s));
            let obj = Object {
                type_name: TypeName::from(MENU_ITEM_TYPE),
                id: ObjectId(1),
                fields,
            };
            assert_eq!(target_from_field(&obj), Some(t));
        }
    }
}
