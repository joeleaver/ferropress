//! What a Save or Reset says once its form is no longer on screen (the person opened
//! another target, or left Settings, before the answer came): the target is named, as
//! the form that would have shown it is gone. See [`Reports`](super::super::reports).

use super::super::reports::quoted;
use super::SettingsTarget;

/// What a form edits, as a report names it: "Site settings", "Callout settings",
/// "Minimal theme options".
pub(super) fn subject(target: &SettingsTarget) -> String {
    match target {
        SettingsTarget::Site => "Site settings".to_owned(),
        SettingsTarget::Plugin { name, .. } => format!("{name} settings"),
        SettingsTarget::Theme { label } if label.is_empty() => "Theme options".to_owned(),
        SettingsTarget::Theme { label } => format!("{label} theme options"),
    }
}

/// A Save of `subject` was refused: `error` is the server's reason.
pub(super) fn not_saved(subject: &str, error: &str) -> String {
    format!("{subject} were not saved: {error}")
}

/// A Save of `subject` went through.
pub(super) fn saved(subject: &str) -> String {
    format!("{subject} were saved.")
}

/// A Reset of the option labelled `label`, among `subject`, was refused.
pub(super) fn not_reset(subject: &str, label: &str, error: &str) -> String {
    format!(
        "{} ({subject}) was not reset to its default: {error}",
        quoted(label)
    )
}

/// A Reset of the option labelled `label`, among `subject`, went through.
pub(super) fn reset(subject: &str, label: &str) -> String {
    format!("{} ({subject}) was reset to its default.", quoted(label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_target_is_named() {
        assert_eq!(subject(&SettingsTarget::Site), "Site settings");
        let plugin = SettingsTarget::Plugin {
            id: "callout".to_owned(),
            name: "Callout".to_owned(),
        };
        assert_eq!(subject(&plugin), "Callout settings");
        let theme = SettingsTarget::Theme {
            label: "Minimal".to_owned(),
        };
        assert_eq!(subject(&theme), "Minimal theme options");
        // Before its form loaded, the theme has no label yet.
        let unnamed = SettingsTarget::Theme {
            label: String::new(),
        };
        assert_eq!(subject(&unnamed), "Theme options");
    }

    #[test]
    fn a_refusal_names_the_target_and_the_reason() {
        assert_eq!(
            not_saved("Callout settings", "Tone must be one of: info, warn"),
            "Callout settings were not saved: Tone must be one of: info, warn"
        );
        assert_eq!(saved("Site settings"), "Site settings were saved.");
        assert_eq!(
            not_reset("Minimal theme options", "Accent", "boom"),
            "\u{201c}Accent\u{201d} (Minimal theme options) was not reset to its default: boom"
        );
        assert_eq!(
            reset("Minimal theme options", "Accent"),
            "\u{201c}Accent\u{201d} (Minimal theme options) was reset to its default."
        );
    }
}
