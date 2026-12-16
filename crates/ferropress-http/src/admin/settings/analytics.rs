//! The analytics rule the schema alone can't check: the id's format depends on the provider
//! chosen beside it (`ferropress_render_form::analytics`). A save that sets a provider, or
//! changes the id while one is set, must carry an id in that provider's format; the id is
//! saved in its canonical form (a GA4 id in upper case, space around it dropped).
//!
//! As with the reading rules, a save that changes neither key is never refused for them, so
//! a stored value written some other way doesn't block unrelated edits (the public pages
//! read such a value as "no analytics"). With the provider at "none" the id isn't checked:
//! nothing renders it, and it is checked when a provider is chosen again.

use serde_json::{Map, Value as JsonValue};

use ferropress_render_form::AnalyticsProvider;
use ferropress_render_form::analytics::{ID_KEY, PROVIDER_KEY};

use super::super::AdminError;

/// Check the analytics rule for saving `clean` (validated, coerced values) over `current`
/// (the values stored now, defaults overlaid), and put the canonical id into `clean` when
/// the save sends one.
pub(super) fn check(
    current: &Map<String, JsonValue>,
    clean: &mut Map<String, JsonValue>,
) -> Result<(), AdminError> {
    let changed = |key: &str| clean.get(key).is_some_and(|v| current.get(key) != Some(v));
    if !changed(PROVIDER_KEY) && !changed(ID_KEY) {
        return Ok(());
    }
    let after = |key: &str| {
        clean
            .get(key)
            .or_else(|| current.get(key))
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    // The schema's Select already refused a provider it doesn't offer.
    let Some(provider) = AnalyticsProvider::from_setting(&after(PROVIDER_KEY)) else {
        return Ok(());
    };
    let id = provider
        .parse_id(&after(ID_KEY))
        .map_err(|message| AdminError::BadRequest(message).on_field(ID_KEY))?;
    if clean.contains_key(ID_KEY) {
        clean.insert(ID_KEY.to_owned(), JsonValue::String(id.as_str().to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(pairs: &[(&str, &str)]) -> Map<String, JsonValue> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), json!(v)))
            .collect()
    }

    fn field_of(err: AdminError) -> String {
        match err {
            AdminError::Field { field, .. } => field.into_owned(),
            other => panic!("expected a field error, got {other:?}"),
        }
    }

    #[test]
    fn choosing_ga4_needs_a_valid_id_and_saves_it_canonical() {
        let current = map(&[(PROVIDER_KEY, "none"), (ID_KEY, "")]);
        let mut clean = map(&[(PROVIDER_KEY, "ga4"), (ID_KEY, " g-abc123 ")]);
        check(&current, &mut clean).expect("valid");
        assert_eq!(clean[ID_KEY], json!("G-ABC123"));

        for bad in ["", "UA-123-1", "G-<script>"] {
            let mut clean = map(&[(PROVIDER_KEY, "ga4"), (ID_KEY, bad)]);
            let err = check(&current, &mut clean).expect_err(bad);
            assert_eq!(field_of(err), ID_KEY, "{bad:?} is refused on the id");
        }
        // Choosing GA4 alone, over a stored id that isn't one, is refused on the id too.
        let stored = map(&[(PROVIDER_KEY, "none"), (ID_KEY, "junk")]);
        let mut clean = map(&[(PROVIDER_KEY, "ga4")]);
        assert_eq!(field_of(check(&stored, &mut clean).unwrap_err()), ID_KEY);
    }

    #[test]
    fn turning_analytics_off_or_leaving_it_alone_is_never_refused() {
        let on = map(&[(PROVIDER_KEY, "ga4"), (ID_KEY, "G-ABC123")]);
        let mut off = map(&[(PROVIDER_KEY, "none"), (ID_KEY, "")]);
        check(&on, &mut off).expect("turning it off");
        // A save of the whole form that changes neither key passes, even over a stored id
        // that would fail now.
        let odd = map(&[(PROVIDER_KEY, "ga4"), (ID_KEY, "junk")]);
        let mut same = odd.clone();
        check(&odd, &mut same).expect("unchanged");
        assert_eq!(same[ID_KEY], json!("junk"));
    }
}
