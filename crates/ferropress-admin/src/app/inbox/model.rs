//! The submissions inbox's rules, without a browser: the tabs and their counts, a
//! row's gist, how a stored value reads, the date filters, and a delivery's line.
//! Visitors wrote every value: these make plain text, which the view shows as text.

use crate::api::{DeliveryRow, FormSummary, SubmissionCounts, Verdict};

/// The inbox's tabs: good submissions, ones the checks doubted, and spam.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tab {
    Inbox,
    Suspect,
    Spam,
}

impl Tab {
    pub(super) const ALL: [Tab; 3] = [Tab::Inbox, Tab::Suspect, Tab::Spam];

    pub(super) fn label(self) -> &'static str {
        match self {
            Tab::Inbox => "Inbox",
            Tab::Suspect => "Suspect",
            Tab::Spam => "Spam",
        }
    }

    pub(super) fn verdict(self) -> Verdict {
        match self {
            Tab::Inbox => Verdict::Ok,
            Tab::Suspect => Verdict::Suspect,
            Tab::Spam => Verdict::Spam,
        }
    }

    /// How many submissions of `counts` the tab holds.
    pub(super) fn count(self, counts: SubmissionCounts) -> usize {
        match self {
            Tab::Inbox => counts.total.saturating_sub(counts.suspect + counts.spam),
            Tab::Suspect => counts.suspect,
            Tab::Spam => counts.spam,
        }
    }
}

/// The counts of the forms the inbox shows: the one chosen, or all of them.
pub(super) fn counts_for(forms: &[FormSummary], form: Option<&str>) -> SubmissionCounts {
    forms
        .iter()
        .filter(|f| form.is_none_or(|uuid| f.uuid == uuid))
        .fold(SubmissionCounts::default(), |mut sum, f| {
            sum.total += f.counts.total;
            sum.unread += f.counts.unread;
            sum.suspect += f.counts.suspect;
            sum.spam += f.counts.spam;
            sum
        })
}

/// What a value says, as plain text: a choice's several picks joined, a tick as
/// Yes or No, and `None` for a field left empty.
pub(super) fn value_text(value: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    let text = match value {
        Value::Null => return None,
        Value::Bool(true) => "Yes".to_owned(),
        Value::Bool(false) => "No".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(items) => items
            .iter()
            .filter_map(value_text)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => value.to_string(),
    };
    (!text.trim().is_empty()).then_some(text)
}

/// The most of a value a row shows.
const GIST_CHARS: usize = 80;

/// A row's gist: its first three filled-in values, each cut short.
pub(super) fn gist(values: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    values
        .values()
        .filter_map(value_text)
        .take(3)
        .map(|text| {
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if line.chars().count() > GIST_CHARS {
                let cut: String = line.chars().take(GIST_CHARS - 1).collect();
                format!("{}\u{2026}", cut.trim_end())
            } else {
                line
            }
        })
        .collect()
}

/// A date field's day (`YYYY-MM-DD`) as the instant it starts at, `offset_minutes`
/// east of UTC (the browser's zone), in RFC 3339; `until` gives the next day's start,
/// so the day itself is included. `None` for an empty or malformed day.
pub(super) fn day_bound(day: &str, offset_minutes: i32, until: bool) -> Option<String> {
    let mut parts = day.trim().splitn(3, '-');
    let (y, m, d): (i32, u32, u32) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if !(1..=12).contains(&m) || d == 0 || d > days_in(y, m) {
        return None;
    }
    let (y, m, d) = if until { next_day(y, m, d) } else { (y, m, d) };
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let off = offset_minutes.unsigned_abs();
    Some(format!(
        "{y:04}-{m:02}-{d:02}T00:00:00{sign}{:02}:{:02}",
        off / 60,
        off % 60
    ))
}

fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn next_day(y: i32, m: u32, d: u32) -> (i32, u32, u32) {
    if d < days_in(y, m) {
        (y, m, d + 1)
    } else if m < 12 {
        (y, m + 1, 1)
    } else {
        (y + 1, 1, 1)
    }
}

/// A delivery as a line: what it went to and how it stands.
pub(super) fn delivery_line(d: &DeliveryRow) -> String {
    let target = match d.kind.as_str() {
        "webhook" => "Webhook".to_owned(),
        kind => match kind.strip_prefix("plugin:") {
            Some(action) => format!("Plugin action {action}"),
            None => kind.to_owned(),
        },
    };
    let tries = match d.attempts {
        0 => String::new(),
        1 => " after 1 try".to_owned(),
        n => format!(" after {n} tries"),
    };
    let state = match d.state.as_str() {
        "done" => format!("delivered{tries}"),
        "pending" => "waiting to be sent".to_owned(),
        "running" => "sending now".to_owned(),
        "held" => "held: the submission is suspect or spam, so it wasn\u{2019}t sent".to_owned(),
        "dead" => format!("gave up{tries}"),
        other => other.to_owned(),
    };
    format!("{target}: {state}")
}

/// A check's signal as the author reads it; a signal this doesn't know reads as its
/// name, its underscores spaces.
pub(super) fn signal_text(signal: &str) -> String {
    match signal {
        "no_ticket" => {
            "sent without the page\u{2019}s timing ticket (JavaScript was off, or a script)"
                .to_owned()
        }
        "honeypot" => "filled in the hidden trap field".to_owned(),
        other => other.replace('_', " "),
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
