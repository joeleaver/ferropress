//! `Term.meta._rev`: the settling-write counter that doubles as the update path's
//! optimistic-concurrency token (SF12).

use ferropress_core::TERM_TYPE;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use crate::AppState;
use crate::admin::AdminError;

/// The current `Term.meta._rev` counter (default `0` for a never-touched term) — the
/// OPTIMISTIC-CONCURRENCY token [`super::UpdateTermRequest::expected_rev`] checks against
/// (SF12), and what [`super::TermDto`]/[`super::TermRef`] echo so the client can capture it. Reading
/// this costs nothing extra: every caller already has the `Object` in hand (a `list`
/// scan row, or `update`'s already-fetched `current`).
pub(super) fn rev_of(obj: &Object) -> i64 {
    match obj.get("meta") {
        Some(Value::Json(j)) => j
            .get("_rev")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0),
        _ => 0,
    }
}

/// The NEXT `meta` JSON value with `_rev` incremented by one from `obj`'s CURRENT
/// meta (preserving any other meta keys), plus that new rev — the shared bump
/// [`touch_term`] and `update`'s own settling write both apply, so the counter can
/// never drift between the two mutation paths that advance it.
pub(super) fn bumped_meta(obj: &Object) -> (serde_json::Value, i64) {
    let mut meta = match obj.get("meta") {
        Some(Value::Json(j)) if j.is_object() => j.clone(),
        _ => serde_json::json!({}),
    };
    let rev = rev_of(obj) + 1;
    meta.as_object_mut()
        .expect("meta is an object by construction above")
        .insert("_rev".to_owned(), serde_json::Value::from(rev));
    (meta, rev)
}

/// Bump `Term.meta._rev` and persist it — one deliberate `Term` Update emitted AFTER
/// all (eventless) link work, so the serve-side reload always fires on a settled
/// state. The `touch_menu` idiom; must run under `taxonomy_lock`, last. Returns the
/// new rev (create's response echoes it; `settle_children`'s delete-path callers
/// discard it — they only need the settling write to happen).
pub(super) async fn touch_term(state: &AppState, id: ObjectId) -> Result<i64, AdminError> {
    let obj = state.store.get(&TypeName::from(TERM_TYPE), id).await?;
    let (meta, rev) = bumped_meta(&obj);
    let mut patch = FieldMap::new();
    patch.insert("meta".to_owned(), Value::Json(meta));
    state
        .store
        .update(&TypeName::from(TERM_TYPE), id, patch)
        .await?;
    Ok(rev)
}
