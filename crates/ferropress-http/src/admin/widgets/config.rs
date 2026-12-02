//! Widget input hygiene: the size caps, area-key and title validation, and building a
//! widget's stored `config` from a submission (document-replace over the kind's defaults,
//! with Custom HTML sanitized).

use serde_json::Value as JsonValue;

use ferropress_core::sanitize_widget_html;
// `INACTIVE_AREA` is the one accepted `_`-prefixed (reserved) area key: the non-rendering
// PARKING column WordPress calls "Inactive Widgets" (Owner Q&A #4). The `_` prefix is
// reserved for system areas core may add later, so an admin-typed area key can never collide
// with one; every OTHER `_`-prefixed key is refused. The serve crate owns the constant (its
// widget board skips the area); this module owns the reservation.
use ferropress_render_form::ControlKind;
use ferropress_serve::{INACTIVE_AREA, WidgetSpec};

use crate::admin::AdminError;

/// A hard cap on widgets per area — applies to `_inactive` too (Owner Q&A #4: the
/// parking area is bounded like any other, not exempt).
pub(super) const MAX_WIDGETS_PER_AREA: usize = 50;
/// A site-wide cap: the composed `widgets` ctx map ships every area on every
/// request under the permissive (no-`WidgetArea`-catalog) contract, so the total
/// count is bounded independently of any one area.
pub(super) const MAX_WIDGETS_TOTAL: usize = 500;
/// Custom HTML's raw `html`, checked PRE-sanitize. Sanitization can EXPAND the
/// string (entity-encoding), so [`build_config`] asserts the cap AGAIN on the
/// sanitized output before it ever reaches the store.
pub(super) const MAX_CUSTOM_HTML_BYTES: usize = 64 * 1024;
/// Every OTHER `TextArea` field's cap (custom_html's `html` uses the larger,
/// dedicated cap above instead).
pub(super) const MAX_TEXT_BYTES: usize = 32 * 1024;
/// A widget's plain-text title (`Widget.title`, never a config key — MF24).
pub(super) const MAX_WIDGET_TITLE: usize = 200;
/// Total serialized `config` size, checked after document-replace + sanitize.
pub(super) const MAX_WIDGET_CONFIG_BYTES: usize = 128 * 1024;
/// Area keys: `MAX_AREA_KEY_LEN` chars, the SAME ASCII charset theme location
/// keys use (`themes.rs`'s own doc: "reuses the plugin-id charset" — a dot-free
/// ASCII id).
pub(super) const MAX_AREA_KEY_LEN: usize = 100;

/// Trim + validate a widget area key: non-empty, ≤ [`MAX_AREA_KEY_LEN`] chars, the
/// plugin-id ASCII charset (alphanumeric / `-` / `_` — `themes.rs`'s own location-key
/// precedent), and the `_` prefix reserved for [`INACTIVE_AREA`] alone. Otherwise
/// permissive: NO `WidgetArea` catalog backs this (a stranded/unknown area string is
/// a supported, surfaced concept, not an error) — this only rejects a MALFORMED key,
/// never an unrecognized one.
pub(super) fn validate_area_key(raw: &str) -> Result<String, AdminError> {
    let key = raw.trim();
    if key.is_empty() {
        return Err(AdminError::BadRequest("an area key is required".to_owned()));
    }
    if key.chars().count() > MAX_AREA_KEY_LEN {
        return Err(AdminError::BadRequest(format!(
            "area key must be at most {MAX_AREA_KEY_LEN} characters"
        )));
    }
    if !ferropress_core::is_valid_plugin_id(key) {
        return Err(AdminError::BadRequest(format!(
            "area key {key:?} may only contain letters, digits, `-`, and `_`"
        )));
    }
    if key.starts_with('_') && key != INACTIVE_AREA {
        return Err(AdminError::BadRequest(format!(
            "the `_` prefix is reserved for system areas; {key:?} is not one"
        )));
    }
    Ok(key.to_owned())
}

/// Trim + validate a widget title: no charset restriction (it is plain text,
/// escaped at render time like any other typed field), just the length cap. An
/// empty title is legal — WordPress renders no title chrome for a blank one.
pub(super) fn validate_title(raw: &str) -> Result<String, AdminError> {
    let title = raw.trim();
    if title.chars().count() > MAX_WIDGET_TITLE {
        return Err(AdminError::BadRequest(format!(
            "title must be at most {MAX_WIDGET_TITLE} characters"
        )));
    }
    Ok(title.to_owned())
}

/// Build the stored `config` for `kind` from a submitted values map: the kind's
/// schema DEFAULTS overlaid with the coerced submission — never `coerce_values`'
/// bare merge, which leaves an un-submitted key's stored/default value untouched
/// (built for Settings PATCH semantics, not this document-replace contract). No
/// ghost key survives a schema evolution; an absent-key behavior is deterministic.
///
/// Custom HTML's `html` is sanitized as a KIND-SPECIFIC post-coerce step OUTSIDE
/// the form machinery (no `ControlKind` sanitizes HTML — `TextArea` accepts any
/// string verbatim). For an EMPTY-schema kind (`pages`/`search`/`meta`) this
/// naturally returns an empty map regardless of what was submitted — `fields()`
/// and `defaults()` are both empty, so there is nothing to coerce or reject.
pub(super) fn build_config(
    spec: &WidgetSpec,
    submitted: &serde_json::Map<String, JsonValue>,
) -> Result<serde_json::Map<String, JsonValue>, AdminError> {
    // Pre-sanitize size guard on the SUBMITTED bytes — sanitize can only be
    // assessed after coerce/sanitize run, but the raw-input cap must reject a
    // huge payload before spending any work on it.
    if spec.kind == "custom_html"
        && let Some(JsonValue::String(html)) = submitted.get("html")
        && html.len() > MAX_CUSTOM_HTML_BYTES
    {
        return Err(AdminError::BadRequest(format!(
            "custom HTML must be at most {MAX_CUSTOM_HTML_BYTES} bytes"
        )));
    }

    let coerced = spec.schema.coerce_values(submitted).map_err(|errs| {
        let detail = errs
            .iter()
            .map(|e| format!("{}: {}", e.key, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        AdminError::BadRequest(format!("invalid {} config — {detail}", spec.kind))
    })?;

    let mut config = spec.schema.defaults();
    for (k, v) in coerced {
        config.insert(k, v);
    }

    if spec.kind == "custom_html"
        && let Some(JsonValue::String(html)) = config.get("html")
    {
        let clean = sanitize_widget_html(html);
        // Sanitization can EXPAND via entity-encoding — assert the cap again on
        // the OUTPUT before it ever reaches the store.
        if clean.len() > MAX_CUSTOM_HTML_BYTES {
            return Err(AdminError::BadRequest(format!(
                "sanitized HTML exceeds {MAX_CUSTOM_HTML_BYTES} bytes"
            )));
        }
        config.insert("html".to_owned(), JsonValue::String(clean));
    }

    // Every OTHER TextArea field (custom_html's `html`, handled above, is
    // excluded) is capped at MAX_TEXT_BYTES.
    for field in spec.schema.fields() {
        if spec.kind == "custom_html" && field.key == "html" {
            continue;
        }
        if matches!(field.widget, ControlKind::TextArea)
            && let Some(JsonValue::String(s)) = config.get(&field.key)
            && s.len() > MAX_TEXT_BYTES
        {
            return Err(AdminError::BadRequest(format!(
                "{} must be at most {MAX_TEXT_BYTES} bytes",
                field.label
            )));
        }
    }

    let total_bytes = serde_json::to_vec(&config)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if total_bytes > MAX_WIDGET_CONFIG_BYTES {
        return Err(AdminError::BadRequest(format!(
            "widget config must be at most {MAX_WIDGET_CONFIG_BYTES} bytes"
        )));
    }

    Ok(config)
}
