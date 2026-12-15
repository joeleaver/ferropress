//! The Forms screen's rules, without a browser: the settings panel's fields and what
//! they make, the warning before a save drops or retypes fields that have answers, and
//! the list's words.

use ferropress_core::forms::{
    EntityLink, FORM_MESSAGE_MAX, FormSettings, LinkKind, MIN_SECONDS_MAX, RETENTION_DAYS_DEFAULT,
    RETENTION_DAYS_RANGE, Retention,
};

use crate::api::{FormPlace, FormSummary};

/// How long submissions are kept, as the panel offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keep {
    Days,
    Forever,
    UntilDelivered,
}

impl Keep {
    pub(super) const ALL: [Keep; 3] = [Keep::Days, Keep::Forever, Keep::UntilDelivered];

    pub(super) fn label(self) -> &'static str {
        match self {
            Keep::Days => "For a number of days",
            Keep::Forever => "Until I delete them",
            Keep::UntilDelivered => "Until every action has them",
        }
    }
}

/// The settings panel's fields, as typed.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SettingsForm {
    pub success: String,
    /// Where a good submission goes instead of the message: a page's id, or empty.
    pub redirect: String,
    pub closed: String,
    pub keep: Keep,
    pub days: String,
    pub min_seconds: String,
}

impl SettingsForm {
    /// The fields showing `settings`.
    pub(super) fn of(settings: &FormSettings) -> SettingsForm {
        let (keep, days) = match settings.retention {
            Retention::Days(d) => (Keep::Days, d),
            Retention::Forever => (Keep::Forever, RETENTION_DAYS_DEFAULT),
            Retention::UntilDelivered => (Keep::UntilDelivered, RETENTION_DAYS_DEFAULT),
        };
        SettingsForm {
            success: settings.success_message.clone(),
            redirect: settings
                .redirect_to
                .map(|r| link_value(&r))
                .unwrap_or_default(),
            closed: settings.closed_message.clone(),
            keep,
            days: days.to_string(),
            min_seconds: settings.antispam.min_seconds.to_string(),
        }
    }

    /// The settings these fields make from `base` (what they don't show, a challenge
    /// or rate limits set through MCP, is kept); `Err` names what to fix.
    pub(super) fn apply(&self, base: &FormSettings) -> Result<FormSettings, String> {
        let mut out = base.clone();
        out.success_message = message("The message after a good submission", &self.success)?;
        out.closed_message = message("The message when closed", &self.closed)?;
        out.redirect_to = parse_link(&self.redirect)?;
        out.retention = match self.keep {
            Keep::Forever => Retention::Forever,
            Keep::UntilDelivered => Retention::UntilDelivered,
            Keep::Days => match self.days.trim().parse::<u32>() {
                Ok(d) if RETENTION_DAYS_RANGE.contains(&d) => Retention::Days(d),
                _ => {
                    return Err(format!(
                        "Keep submissions for {} to {} days.",
                        RETENTION_DAYS_RANGE.start(),
                        RETENTION_DAYS_RANGE.end()
                    ));
                }
            },
        };
        out.antispam.min_seconds = match self.min_seconds.trim().parse::<u32>() {
            Ok(s) if s <= MIN_SECONDS_MAX => s,
            _ => {
                return Err(format!(
                    "The least time to fill the form in is 0 to {MIN_SECONDS_MAX} seconds."
                ));
            }
        };
        Ok(out)
    }
}

fn message(what: &str, text: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err(format!("{what} can\u{2019}t be empty."));
    }
    let n = text.chars().count();
    if n > FORM_MESSAGE_MAX {
        return Err(format!(
            "{what} is {n} characters; the most is {FORM_MESSAGE_MAX}."
        ));
    }
    Ok(text.to_owned())
}

/// A link as the redirect select's value: `page:7`, `post:12`.
pub(super) fn link_value(link: &EntityLink) -> String {
    let kind = match link.kind {
        LinkKind::Post => "post",
        LinkKind::Page => "page",
    };
    format!("{kind}:{}", link.id)
}

fn parse_link(value: &str) -> Result<Option<EntityLink>, String> {
    if value.is_empty() {
        return Ok(None);
    }
    let parsed = value.split_once(':').and_then(|(kind, id)| {
        let kind = match kind {
            "post" => LinkKind::Post,
            "page" => LinkKind::Page,
            _ => return None,
        };
        Some(EntityLink {
            kind,
            id: id.parse().ok()?,
        })
    });
    parsed
        .map(Some)
        .ok_or_else(|| "Pick the page a good submission goes to again.".to_owned())
}

/// What a save would do to the answers already stored, for a form that has some:
/// the fields it removes and the ones whose kind it changes, by their saved label.
/// Their stored values stay (in the inbox and exports, as an earlier field), but new
/// submissions won't fill them. `None` when the save touches no field with answers.
pub(super) fn field_change_warning(
    submissions: usize,
    saved: &[(String, &'static str)],
    now: &[(String, &'static str)],
    labels: &dyn Fn(&str) -> String,
) -> Option<String> {
    if submissions == 0 {
        return None;
    }
    let mut lines = Vec::new();
    for (name, ty) in saved {
        match now.iter().find(|(n, _)| n == name) {
            None => lines.push(format!("{} is removed", labels(name))),
            Some((_, t)) if t != ty => lines.push(format!(
                "{} changes from {} to {}",
                labels(name),
                kind_word(ty),
                kind_word(t)
            )),
            Some(_) => {}
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "This form has {} with answers to fields this save changes:\n\n{}\n\nThe answers already \
         stored are kept, under the field\u{2019}s last label, but new submissions won\u{2019}t fill \
         them in. A renamed field counts as removed. Save anyway?",
        count(submissions, "submission", "submissions"),
        lines
            .iter()
            .map(|l| format!("\u{2022} {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

/// A control type as the author reads it.
fn kind_word(ty: &str) -> &'static str {
    use ferropress_editor_bridge::form_edit::FieldType;
    FieldType::ALL
        .into_iter()
        .find(|t| t.control(String::new()).type_name() == ty)
        .map(FieldType::label)
        .unwrap_or("another kind")
}

/// `n` and its noun, singular or plural.
pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Where a form shows, for the list: "Contact us (page), Footer (widget)".
pub(super) fn shown_on(places: &[FormPlace]) -> String {
    if places.is_empty() {
        return "Not shown anywhere".to_owned();
    }
    places
        .iter()
        .map(|p| {
            let label = if p.label.is_empty() {
                format!("#{}", p.id)
            } else {
                p.label.clone()
            };
            format!("{label} ({})", p.kind)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The question before a form is deleted for good: what goes with it.
pub(super) fn delete_question(form: &FormSummary) -> String {
    let total = form.counts.total;
    if total == 0 {
        format!(
            "Delete \u{201c}{}\u{201d} for good? It has no submissions. This can\u{2019}t be undone.",
            form.title
        )
    } else {
        format!(
            "Delete \u{201c}{}\u{201d} for good, with its {}? Export them first if you need them. \
             This can\u{2019}t be undone.",
            form.title,
            count(total, "submission", "submissions")
        )
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
