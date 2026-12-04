//! Theme-declared settings: the options a theme's `theme.toml` declares under `[settings]`
//! (an integer with bounds, a choice from a list, an on/off switch, a short line of text),
//! which the admin edits under Appearance and templates read as `theme_settings.<key>`.
//!
//! A declaration is validated strictly when the theme loads (a bad one rejects the theme, like
//! any other manifest fault). A stored value is validated strictly when it is written (an
//! out-of-range number or an unlisted choice is refused, never clamped), and again when it is
//! read, since the theme may have been edited since: a value its current declaration no longer
//! allows falls back to the declared default.
//!
//! Values live in `Setting` rows under `theme.<theme id>.<key>`
//! ([`ferropress_core::entity::theme_setting_key`]), so each theme keeps its own values when
//! the site switches between themes.

use std::fmt;

use ferropress_core::entity::theme_setting_prefix;
use ferropress_render_form::{Choice, ControlKind, Field, FormSchema, FormSection, TextFormat};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value as JsonValue};

/// The template global the resolved values are exposed under.
pub const THEME_SETTINGS_GLOBAL: &str = "theme_settings";

/// The longest key a theme may declare.
const MAX_KEY_LEN: usize = 64;
/// A text option's `max_length` when the theme gives none, and the most it may give.
const DEFAULT_TEXT_MAX: usize = 200;
const TEXT_MAX_LIMIT: usize = 1000;

/// What kind of value an option holds, with its constraints.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThemeSettingKind {
    /// A whole number in `min..=max`.
    Integer { min: i64, max: i64 },
    /// One of `options`, stored as the option's value.
    Select { options: Vec<Choice> },
    /// On or off.
    Boolean,
    /// One line of plain text, at most `max_length` characters. Templates receive it
    /// autoescaped, like every other value.
    Text { max_length: usize },
}

/// One declared option.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThemeSetting {
    /// The option's key: what templates write after `theme_settings.`.
    pub key: String,
    pub label: String,
    pub help: Option<String>,
    /// The value used until the admin sets one (always valid for `kind`).
    pub default: JsonValue,
    #[serde(flatten)]
    pub kind: ThemeSettingKind,
}

/// A theme's declared options, in the order its `theme.toml` lists them (the order the admin
/// form shows them in). Empty for a theme that declares none.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ThemeSettings(Vec<ThemeSetting>);

impl ThemeSettings {
    /// Every declared option, in declaration order.
    pub fn iter(&self) -> impl Iterator<Item = &ThemeSetting> {
        self.0.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The option declared under `key`.
    pub fn get(&self, key: &str) -> Option<&ThemeSetting> {
        self.0.iter().find(|s| s.key == key)
    }

    /// Every option's default, keyed by option key.
    pub fn defaults(&self) -> Map<String, JsonValue> {
        self.0
            .iter()
            .map(|s| (s.key.clone(), s.default.clone()))
            .collect()
    }

    /// The values templates see for theme `theme_id`: each option's stored value from
    /// `stored` (every `theme.*` `Setting` row, full key → parsed value) when the current
    /// declaration allows it, else its default. A stored value the declaration no longer
    /// allows is logged and ignored, never an error: the page must still render.
    pub fn resolve(
        &self,
        theme_id: &str,
        stored: &Map<String, JsonValue>,
    ) -> Map<String, JsonValue> {
        let prefix = theme_setting_prefix(theme_id);
        self.0
            .iter()
            .map(|setting| {
                let value = match stored.get(&format!("{prefix}{}", setting.key)) {
                    Some(raw) => setting.validate(raw).unwrap_or_else(|e| {
                        tracing::warn!(theme = theme_id, key = %setting.key, error = %e,
                            "stored theme setting is no longer valid; using its default");
                        setting.default.clone()
                    }),
                    None => setting.default.clone(),
                };
                (setting.key.clone(), value)
            })
            .collect()
    }

    /// The options of theme `theme_id` whose [`resolve`](Self::resolve)d value is one the
    /// owner saved, not a default: a declared option with a stored value the current
    /// declaration allows. In declaration order. A stored value the declaration no longer
    /// allows is not listed (templates see the default for it), and neither is a stored
    /// key the theme no longer declares.
    pub fn saved(&self, theme_id: &str, stored: &Map<String, JsonValue>) -> Vec<String> {
        let prefix = theme_setting_prefix(theme_id);
        self.0
            .iter()
            .filter(|setting| {
                stored
                    .get(&format!("{prefix}{}", setting.key))
                    .is_some_and(|raw| setting.validate(raw).is_ok())
            })
            .map(|setting| setting.key.clone())
            .collect()
    }

    /// The admin form for these options: one section, fields keyed by option key.
    pub fn form_schema(&self) -> FormSchema {
        if self.0.is_empty() {
            return FormSchema::default();
        }
        FormSchema {
            sections: vec![FormSection {
                id: "theme".to_owned(),
                title: "Theme options".to_owned(),
                help: None,
                fields: self.0.iter().map(ThemeSetting::field).collect(),
            }],
        }
    }

    /// Parse the manifest's `[settings]` table strictly. Every fault names the option.
    pub(super) fn from_manifest(raw: Option<RawSettings>) -> Result<Self, String> {
        let Some(RawSettings(entries)) = raw else {
            return Ok(Self::default());
        };
        let mut out: Vec<ThemeSetting> = Vec::with_capacity(entries.len());
        for (key, raw) in entries {
            if out.iter().any(|s| s.key == key) {
                return Err(format!("settings: `{key}` is declared twice"));
            }
            out.push(
                raw.into_setting(&key)
                    .map_err(|e| format!("settings.{key}: {e}"))?,
            );
        }
        Ok(Self(out))
    }
}

/// `value` as an `i64` if it is a whole number: an integer, or a float with no fractional
/// part inside the `i64` range. The admin's number field sends every number as a float
/// (`3.0`), so a whole float must count; `2.5` does not.
fn whole_number(value: &JsonValue) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n);
    }
    let f = value.as_f64()?;
    // `i64::MAX as f64` rounds up to 2^63, which is out of range, so the upper bound is strict.
    (f.fract() == 0.0 && f >= i64::MIN as f64 && f < i64::MAX as f64).then_some(f as i64)
}

impl ThemeSetting {
    /// Check `value` against this option and return it in stored form, or say why not.
    /// Strict: out-of-range numbers and unlisted choices are refused, never clamped.
    pub fn validate(&self, value: &JsonValue) -> Result<JsonValue, String> {
        match &self.kind {
            ThemeSettingKind::Integer { min, max } => {
                let n = whole_number(value)
                    .ok_or_else(|| format!("expected a whole number, got {value}"))?;
                if n < *min || n > *max {
                    return Err(format!("{n} is outside {min}..={max}"));
                }
                Ok(n.into())
            }
            ThemeSettingKind::Select { options } => {
                let v = value
                    .as_str()
                    .ok_or_else(|| format!("expected one of the options, got {value}"))?;
                if !options.iter().any(|o| o.value == v) {
                    let allowed: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
                    return Err(format!("{v:?} is not one of {allowed:?}"));
                }
                Ok(v.into())
            }
            ThemeSettingKind::Boolean => value
                .as_bool()
                .map(JsonValue::from)
                .ok_or_else(|| format!("expected true or false, got {value}")),
            ThemeSettingKind::Text { max_length } => {
                let v = value
                    .as_str()
                    .ok_or_else(|| format!("expected text, got {value}"))?;
                if v.chars().any(char::is_control) {
                    return Err("text must be a single line with no control characters".to_owned());
                }
                let len = v.chars().count();
                if len > *max_length {
                    return Err(format!(
                        "{len} characters is over the limit of {max_length}"
                    ));
                }
                Ok(v.into())
            }
        }
    }

    /// This option as an admin form field.
    fn field(&self) -> Field {
        let widget = match &self.kind {
            ThemeSettingKind::Integer { min, max } => ControlKind::Number {
                min: Some(*min as f64),
                max: Some(*max as f64),
                step: Some(1.0),
                unit: None,
            },
            ThemeSettingKind::Select { options } => ControlKind::Select {
                options: options.clone(),
            },
            ThemeSettingKind::Boolean => ControlKind::Toggle { text: None },
            ThemeSettingKind::Text { .. } => ControlKind::Text {
                format: TextFormat::Plain,
            },
        };
        // The form has no length limit of its own, so a text option states its limit in the
        // help line rather than leaving the admin to find it from a refused save.
        let help = match &self.kind {
            ThemeSettingKind::Text { max_length } => {
                let limit = format!("At most {max_length} characters.");
                Some(match &self.help {
                    Some(help) => format!("{help} {limit}"),
                    None => limit,
                })
            }
            _ => self.help.clone(),
        };
        Field {
            key: self.key.clone(),
            label: self.label.clone(),
            help,
            default: self.default.clone(),
            widget,
            visible_when: None,
        }
    }
}

/// Whether `key` may name an option: an ASCII letter, then letters, digits or `_`, so that
/// `theme_settings.<key>` is plain attribute access in a template.
fn is_valid_key(key: &str) -> bool {
    let mut chars = key.chars();
    key.len() <= MAX_KEY_LEN
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The manifest's `[settings]` table, entries kept in the order the file lists them (a
/// `BTreeMap` would sort them, and the admin form shows them in this order).
#[derive(Debug, Default)]
pub(super) struct RawSettings(Vec<(String, RawSetting)>);

impl<'de> Deserialize<'de> for RawSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = RawSettings;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a table of settings, one sub-table per option")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawSettings, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry::<String, RawSetting>()? {
                    entries.push(entry);
                }
                Ok(RawSettings(entries))
            }
        }
        deserializer.deserialize_map(InOrder)
    }
}

/// One `[settings.<key>]` table as written. Fields that don't apply to its `type` are
/// rejected in [`RawSetting::into_setting`], so a typo can't silently do nothing.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawSetting {
    #[serde(rename = "type")]
    kind: String,
    label: String,
    help: Option<String>,
    default: toml::Value,
    min: Option<i64>,
    max: Option<i64>,
    options: Option<Vec<RawChoice>>,
    max_length: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChoice {
    value: String,
    label: String,
}

impl RawSetting {
    fn into_setting(self, key: &str) -> Result<ThemeSetting, String> {
        if !is_valid_key(key) {
            return Err(format!(
                "invalid key (expected an ASCII letter, then letters, digits or `_`, at most \
                 {MAX_KEY_LEN} characters)"
            ));
        }
        let label = self.label.trim().to_owned();
        if label.is_empty() {
            return Err("`label` is blank".to_owned());
        }
        let help = self
            .help
            .map(|h| h.trim().to_owned())
            .filter(|h| !h.is_empty());
        let unused = |name: &str, set: bool| -> Result<(), String> {
            match set {
                true => Err(format!("`{name}` does not apply to type {:?}", self.kind)),
                false => Ok(()),
            }
        };
        let kind = match self.kind.as_str() {
            "integer" => {
                unused("options", self.options.is_some())?;
                unused("max_length", self.max_length.is_some())?;
                let (Some(min), Some(max)) = (self.min, self.max) else {
                    return Err("an integer needs both `min` and `max`".to_owned());
                };
                if min > max {
                    return Err(format!("`min` ({min}) is greater than `max` ({max})"));
                }
                ThemeSettingKind::Integer { min, max }
            }
            "select" => {
                unused("min", self.min.is_some())?;
                unused("max", self.max.is_some())?;
                unused("max_length", self.max_length.is_some())?;
                let options = self.options.as_deref().unwrap_or_default();
                if options.is_empty() {
                    return Err("a select needs at least one entry in `options`".to_owned());
                }
                let mut choices: Vec<Choice> = Vec::with_capacity(options.len());
                for o in options {
                    // A value is matched exactly (the default, stored values), so it is taken
                    // as written: surrounding spaces are refused rather than trimmed away.
                    let (value, label) = (o.value.as_str(), o.label.trim());
                    if value.trim().is_empty() || label.is_empty() {
                        return Err("every option needs a non-blank `value` and `label`".to_owned());
                    }
                    if value.trim() != value {
                        return Err(format!(
                            "option value {value:?} has leading or trailing spaces"
                        ));
                    }
                    if choices.iter().any(|c| c.value == value) {
                        return Err(format!("option value {value:?} is listed twice"));
                    }
                    choices.push(Choice {
                        value: value.to_owned(),
                        label: label.to_owned(),
                    });
                }
                ThemeSettingKind::Select { options: choices }
            }
            "boolean" => {
                unused("min", self.min.is_some())?;
                unused("max", self.max.is_some())?;
                unused("options", self.options.is_some())?;
                unused("max_length", self.max_length.is_some())?;
                ThemeSettingKind::Boolean
            }
            "text" => {
                unused("min", self.min.is_some())?;
                unused("max", self.max.is_some())?;
                unused("options", self.options.is_some())?;
                let max_length = self.max_length.unwrap_or(DEFAULT_TEXT_MAX);
                if max_length == 0 || max_length > TEXT_MAX_LIMIT {
                    return Err(format!("`max_length` must be 1..={TEXT_MAX_LIMIT}"));
                }
                ThemeSettingKind::Text { max_length }
            }
            other => {
                return Err(format!(
                    "unknown type {other:?} (expected \"integer\", \"select\", \"boolean\" or \"text\")"
                ));
            }
        };
        let mut setting = ThemeSetting {
            key: key.to_owned(),
            label,
            help,
            default: JsonValue::Null,
            kind,
        };
        let default = serde_json::to_value(&self.default).map_err(|e| format!("`default`: {e}"))?;
        setting.default = setting
            .validate(&default)
            .map_err(|e| format!("`default`: {e}"))?;
        Ok(setting)
    }
}

/// The `theme_settings.<key>` references in `variables` (a template's dotted undeclared
/// variables, see [`ferropress_theme::ThemeEngine::referenced_variables`]) that `declared`
/// does not declare, sorted.
pub(super) fn undeclared_references<'a>(
    variables: impl IntoIterator<Item = &'a String>,
    declared: &ThemeSettings,
) -> Vec<String> {
    let prefix = format!("{THEME_SETTINGS_GLOBAL}.");
    let mut out: Vec<String> = variables
        .into_iter()
        .filter_map(|v| v.strip_prefix(&prefix))
        .map(|rest| rest.split('.').next().unwrap_or(rest))
        .filter(|key| declared.get(key).is_none())
        .map(str::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out
}
