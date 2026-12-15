//! A form's own settings (`Form.settings`, `docs/design/forms.md` 1.5), validated by core
//! on every save.
//!
//! Two things are deliberately not settings: whether the form is open (its `status`) and
//! its actions (`Form.actions`, written only through the actions service, which needs
//! `ManageFormActions`).

use std::ops::RangeInclusive;

use crate::error::{CoreError, Result};

/// The message a good submission shows when a form sets none.
pub const SUCCESS_MESSAGE_DEFAULT: &str = "Thanks, we got it.";
/// The message a closed form shows when it sets none.
pub const CLOSED_MESSAGE_DEFAULT: &str = "This form is closed.";
/// The longest a form's success or closed message may be, in characters.
pub const FORM_MESSAGE_MAX: usize = 1_000;
/// How many days a submission is kept when the form says nothing (D4).
pub const RETENTION_DAYS_DEFAULT: u32 = 180;
/// The days a `{days: N}` retention may name.
pub const RETENTION_DAYS_RANGE: RangeInclusive<u32> = 1..=3_650;
/// The time-to-submit a ticket must show when the form says nothing, in seconds.
pub const MIN_SECONDS_DEFAULT: u32 = 3;
/// The most `min_seconds` may be (a ticket older than 24 hours is suspect anyway).
pub const MIN_SECONDS_MAX: u32 = 3_600;
/// The longest a challenge's name (`<plugin id>/<challenge name>`) may be.
const CHALLENGE_NAME_MAX: usize = 200;

/// A form's settings. Every field has a default, so `{}` is a valid settings value; an
/// unknown key is refused (a typo would otherwise be silently ignored).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormSettings {
    /// Plain text shown after a good submission.
    pub success_message: String,
    /// Instead of the message, go to this post or page (by id, so it follows slug
    /// changes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_to: Option<EntityLink>,
    /// Plain text shown when the form is closed, with its fields disabled.
    pub closed_message: String,
    /// How long submissions are kept.
    pub retention: Retention,
    pub antispam: Antispam,
}

impl Default for FormSettings {
    fn default() -> Self {
        Self {
            success_message: SUCCESS_MESSAGE_DEFAULT.to_owned(),
            redirect_to: None,
            closed_message: CLOSED_MESSAGE_DEFAULT.to_owned(),
            retention: Retention::default(),
            antispam: Antispam::default(),
        }
    }
}

/// A post or page a setting points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityLink {
    pub kind: LinkKind,
    pub id: u64,
}

/// What an [`EntityLink`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Post,
    Page,
}

/// How long a form's submissions are kept (`docs/design/forms.md`, 3.4). Spam is kept 7
/// days whatever this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retention {
    /// Deleted this many days after it was submitted ([`RETENTION_DAYS_RANGE`]).
    Days(u32),
    /// Kept until deleted by hand.
    Forever,
    /// Deleted once every one of its deliveries is done. Refused on a form with no
    /// actions (there would be nothing to wait for).
    UntilDelivered,
}

impl Default for Retention {
    fn default() -> Self {
        Retention::Days(RETENTION_DAYS_DEFAULT)
    }
}

/// [`Retention`] on the wire: `{"days": N}`, `"forever"` or `"until_delivered"`.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum RetentionWire {
    Days { days: u32 },
    Named(RetentionName),
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum RetentionName {
    Forever,
    UntilDelivered,
}

impl serde::Serialize for Retention {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match *self {
            Retention::Days(days) => RetentionWire::Days { days },
            Retention::Forever => RetentionWire::Named(RetentionName::Forever),
            Retention::UntilDelivered => RetentionWire::Named(RetentionName::UntilDelivered),
        }
        .serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Retention {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match RetentionWire::deserialize(d)? {
            RetentionWire::Days { days } => Retention::Days(days),
            RetentionWire::Named(RetentionName::Forever) => Retention::Forever,
            RetentionWire::Named(RetentionName::UntilDelivered) => Retention::UntilDelivered,
        })
    }
}

/// A form's anti-abuse settings (`docs/design/forms.md`, 2.3 and 2.5).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Antispam {
    /// A ticket younger than this marks a submission suspect, in seconds (at most
    /// [`MIN_SECONDS_MAX`]).
    pub min_seconds: u32,
    /// The plugin challenge the form shows, `<plugin id>/<challenge name>`. Whether the
    /// plugin offers it is checked where challenges are known (the plugin host).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenge: Option<String>,
    /// This form's own rate limits, in place of the server's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<RateOverrides>,
}

impl Default for Antispam {
    fn default() -> Self {
        Self {
            min_seconds: MIN_SECONDS_DEFAULT,
            challenge: None,
            rate: None,
        }
    }
}

/// A form's own rate limits. Each is positive when set; unset keeps the server's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RateOverrides {
    /// Submissions one client may make to this form a minute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_minute: Option<u32>,
    /// Submissions one client may make to this form an hour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_hour: Option<u32>,
    /// Submissions the form takes a minute from everyone together (none by default: one
    /// client could lock everyone out).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form_per_minute: Option<u32>,
}

fn invalid(detail: String) -> CoreError {
    CoreError::Validation(format!("form settings: {detail}"))
}

fn message(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(invalid(format!("{field} can't be empty")));
    }
    let n = value.chars().count();
    if n > FORM_MESSAGE_MAX {
        return Err(invalid(format!(
            "{field} is {n} characters; the most is {FORM_MESSAGE_MAX}"
        )));
    }
    Ok(())
}

impl FormSettings {
    /// Parse a stored or posted settings value (`null` reads as the defaults).
    pub fn from_json(value: serde_json::Value) -> Result<Self> {
        if value.is_null() {
            return Ok(Self::default());
        }
        serde_json::from_value(value).map_err(|e| invalid(e.to_string()))
    }

    /// Check the settings for a form with `action_count` actions. Whether `redirect_to`
    /// names an existing post or page is the form service's check (it needs the store).
    pub fn validate(&self, action_count: usize) -> Result<()> {
        message("success_message", &self.success_message)?;
        message("closed_message", &self.closed_message)?;
        match self.retention {
            Retention::Days(days) if !RETENTION_DAYS_RANGE.contains(&days) => {
                return Err(invalid(format!(
                    "retention days {days} is outside {}..={}",
                    RETENTION_DAYS_RANGE.start(),
                    RETENTION_DAYS_RANGE.end()
                )));
            }
            Retention::UntilDelivered if action_count == 0 => {
                return Err(invalid(
                    "\"until_delivered\" needs at least one action to wait for; add an action \
                     first, or keep submissions for a number of days"
                        .to_owned(),
                ));
            }
            _ => {}
        }
        let antispam = &self.antispam;
        if antispam.min_seconds > MIN_SECONDS_MAX {
            return Err(invalid(format!(
                "antispam.min_seconds {} is more than {MIN_SECONDS_MAX}",
                antispam.min_seconds
            )));
        }
        if let Some(challenge) = &antispam.challenge {
            let well_formed = challenge.len() <= CHALLENGE_NAME_MAX
                && challenge.split_once('/').is_some_and(|(plugin, name)| {
                    crate::entity::is_valid_plugin_id(plugin)
                        && !name.is_empty()
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                });
            if !well_formed {
                return Err(invalid(format!(
                    "antispam.challenge {challenge:?} must be \"<plugin id>/<challenge name>\""
                )));
            }
        }
        if let Some(rate) = &antispam.rate {
            for (field, value) in [
                ("per_minute", rate.per_minute),
                ("per_hour", rate.per_hour),
                ("form_per_minute", rate.form_per_minute),
            ] {
                if value == Some(0) {
                    return Err(invalid(format!("antispam.rate.{field} must be at least 1")));
                }
            }
        }
        Ok(())
    }
}
