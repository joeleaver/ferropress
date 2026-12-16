//! The **analytics** site setting: which provider measures the public site, and the id the
//! site has with it. Off by default: no provider, nothing measured.
//!
//! Two `Setting` keys hold it: [`PROVIDER_KEY`] (`"none"`, or a provider's
//! [`AnalyticsProvider::as_str`]) and [`ID_KEY`] (the id at that provider). The provider is
//! an enum so another one (Plausible, Umami, …) is a new variant and a new choice in the
//! schema, with no change to what is stored for the ones already there.
//!
//! An id is never free text by the time anything renders it: [`AnalyticsProvider::parse_id`]
//! checks it against the provider's own format and gives back an [`AnalyticsId`], the only
//! way to make one. The settings API refuses a save whose id fails it, and
//! [`Analytics::from_values`] reads a stored value that fails it as "no analytics", so a
//! value written some other way can never reach a page.

use serde::Serialize;
use serde_json::{Map, Value};

/// The `Setting` key of the provider choice.
pub const PROVIDER_KEY: &str = "analytics.provider";
/// The `Setting` key of the id at the chosen provider.
pub const ID_KEY: &str = "analytics.id";
/// The [`PROVIDER_KEY`] value for "no analytics" (the default).
pub const PROVIDER_NONE: &str = "none";

/// The longest id accepted, for any provider: far above any real one, so a value this long
/// is a paste gone wrong rather than an id.
const MAX_ID_LEN: usize = 32;

/// An analytics provider core knows how to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsProvider {
    /// Google Analytics 4, loaded with Google's `gtag.js`. Its id is a measurement id,
    /// `G-` followed by letters and digits.
    Ga4,
}

impl AnalyticsProvider {
    /// Every provider, in the order the settings form offers them.
    pub const ALL: &'static [AnalyticsProvider] = &[AnalyticsProvider::Ga4];

    /// The value stored under [`PROVIDER_KEY`] for this provider.
    pub fn as_str(self) -> &'static str {
        match self {
            AnalyticsProvider::Ga4 => "ga4",
        }
    }

    /// The provider's name, as the settings form shows it.
    pub fn label(self) -> &'static str {
        match self {
            AnalyticsProvider::Ga4 => "Google Analytics 4",
        }
    }

    /// The provider stored as `value`, or `None` for [`PROVIDER_NONE`] or an unknown value.
    pub fn from_setting(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.as_str() == value)
    }

    /// Check `raw` against this provider's id format, and give back the id in its canonical
    /// form (surrounding space dropped; a GA4 id in upper case, as Google writes it). The
    /// error says what an id looks like.
    pub fn parse_id(self, raw: &str) -> Result<AnalyticsId, String> {
        let id = raw.trim();
        match self {
            AnalyticsProvider::Ga4 => {
                let id = id.to_ascii_uppercase();
                let valid = id.len() <= MAX_ID_LEN
                    && id.strip_prefix("G-").is_some_and(is_upper_alphanumeric);
                if valid {
                    Ok(AnalyticsId(id))
                } else if id.is_empty() {
                    Err(
                        "enter the measurement ID (G- then letters and digits, as in \
                         G-ABC123XYZ9), or set the provider to None"
                            .to_owned(),
                    )
                } else {
                    Err(
                        "not a Google Analytics 4 measurement ID: one is G- then letters and \
                         digits, as in G-ABC123XYZ9"
                            .to_owned(),
                    )
                }
            }
        }
    }
}

/// Whether `s` is one or more of `A`–`Z` and `0`–`9`.
fn is_upper_alphanumeric(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// An id that passed its provider's [`AnalyticsProvider::parse_id`]. Made only there, so
/// holding one means the format was checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct AnalyticsId(String);

impl AnalyticsId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The site's analytics, when it has any: a provider and a checked id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Analytics {
    pub provider: AnalyticsProvider,
    pub id: AnalyticsId,
}

impl Analytics {
    /// The analytics a settings values map (schema defaults overlaid with stored `Setting`s)
    /// turns on: `None` when the provider is `"none"` or unknown, or the id fails the
    /// provider's format (a value written around the settings API never renders).
    pub fn from_values(values: &Map<String, Value>) -> Option<Self> {
        let provider = values
            .get(PROVIDER_KEY)
            .and_then(Value::as_str)
            .and_then(AnalyticsProvider::from_setting)?;
        let raw = values.get(ID_KEY).and_then(Value::as_str)?;
        let id = provider.parse_id(raw).ok()?;
        Some(Analytics { provider, id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn values(provider: &str, id: &str) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(PROVIDER_KEY.into(), json!(provider));
        m.insert(ID_KEY.into(), json!(id));
        m
    }

    #[test]
    fn a_ga4_id_is_g_dash_then_letters_and_digits() {
        let ga4 = AnalyticsProvider::Ga4;
        assert_eq!(
            ga4.parse_id("G-ABC123XYZ9").unwrap().as_str(),
            "G-ABC123XYZ9"
        );
        // Pasted with space around it, or in lower case: the canonical form is kept.
        assert_eq!(ga4.parse_id("  g-abc123 ").unwrap().as_str(), "G-ABC123");
        for bad in [
            "",
            "   ",
            "G-",
            "UA-12345-1",
            "ABC123",
            "G-ABC 123",
            "G-ABC\"><script>",
            "G-ABC-123",
            "G-ÄBC",
            "G-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
        ] {
            assert!(ga4.parse_id(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(
            ga4.parse_id("")
                .unwrap_err()
                .contains("enter the measurement ID")
        );
        assert!(ga4.parse_id("UA-1").unwrap_err().contains("G-ABC123XYZ9"));
    }

    #[test]
    fn analytics_is_on_only_with_a_provider_and_a_valid_id() {
        assert_eq!(Analytics::from_values(&Map::new()), None);
        assert_eq!(Analytics::from_values(&values("none", "G-ABC123")), None);
        assert_eq!(
            Analytics::from_values(&values("plausible", "G-ABC123")),
            None
        );
        // A bad id stored around the settings API turns nothing on.
        assert_eq!(Analytics::from_values(&values("ga4", "G-<b>")), None);
        assert_eq!(Analytics::from_values(&values("ga4", "")), None);
        let on = Analytics::from_values(&values("ga4", "g-abc123")).expect("on");
        assert_eq!(on.provider, AnalyticsProvider::Ga4);
        assert_eq!(on.id.as_str(), "G-ABC123");
    }

    #[test]
    fn every_provider_round_trips_through_its_setting_value() {
        for p in AnalyticsProvider::ALL {
            assert_eq!(AnalyticsProvider::from_setting(p.as_str()), Some(*p));
        }
        assert_eq!(AnalyticsProvider::from_setting(PROVIDER_NONE), None);
    }
}
