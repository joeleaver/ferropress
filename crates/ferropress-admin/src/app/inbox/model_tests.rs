//! The inbox's rules (`model`).

use serde_json::json;

use super::*;
use crate::api::FormSummary;

fn form(uuid: &str, total: usize, unread: usize, suspect: usize, spam: usize) -> FormSummary {
    serde_json::from_value(json!({
        "uuid": uuid, "title": uuid, "status": "open", "rev": 1, "definition_version": 1,
        "updated_at": "2026-12-01T00:00:00Z",
        "counts": {"total": total, "unread": unread, "suspect": suspect, "spam": spam},
    }))
    .unwrap()
}

#[test]
fn the_tabs_count_the_chosen_forms() {
    let forms = vec![form("a", 10, 2, 1, 3), form("b", 5, 5, 0, 0)];
    let all = counts_for(&forms, None);
    assert_eq!(Tab::Inbox.count(all), 11);
    assert_eq!(Tab::Suspect.count(all), 1);
    assert_eq!(Tab::Spam.count(all), 3);
    let b = counts_for(&forms, Some("b"));
    assert_eq!(Tab::Inbox.count(b), 5);
    assert_eq!(Tab::Spam.verdict(), Verdict::Spam);
}

#[test]
fn values_read_as_plain_text() {
    assert_eq!(value_text(&json!(null)), None);
    assert_eq!(value_text(&json!("  ")), None);
    assert_eq!(value_text(&json!(true)).as_deref(), Some("Yes"));
    assert_eq!(value_text(&json!(false)).as_deref(), Some("No"));
    assert_eq!(value_text(&json!(4.5)).as_deref(), Some("4.5"));
    assert_eq!(value_text(&json!(["a", "b"])).as_deref(), Some("a, b"));
    // Markup a visitor typed stays the characters they typed.
    assert_eq!(
        value_text(&json!("<b>hi</b>")).as_deref(),
        Some("<b>hi</b>")
    );
}

#[test]
fn a_rows_gist_is_its_first_three_values_cut_short() {
    let long = "word ".repeat(40);
    let values =
        json!({"a": "ann@example.org", "b": null, "c": "line one\nline two", "d": long, "e": "x"});
    let gist = gist(values.as_object().unwrap());
    assert_eq!(gist.len(), 3);
    assert_eq!(gist[0], "ann@example.org");
    assert_eq!(gist[1], "line one line two");
    assert!(gist[2].ends_with('\u{2026}'));
    assert_eq!(gist[2].chars().count(), 80);
}

#[test]
fn a_day_filter_covers_the_whole_day_in_the_browsers_zone() {
    assert_eq!(
        day_bound("2026-12-15", 60, false).as_deref(),
        Some("2026-12-15T00:00:00+01:00")
    );
    assert_eq!(
        day_bound("2026-12-31", -300, true).as_deref(),
        Some("2027-01-01T00:00:00-05:00")
    );
    assert_eq!(
        day_bound("2028-02-28", 0, true).as_deref(),
        Some("2028-02-29T00:00:00+00:00")
    );
    assert_eq!(
        day_bound("2026-02-28", 0, true).as_deref(),
        Some("2026-03-01T00:00:00+00:00")
    );
    assert_eq!(day_bound("2026-02-30", 0, false), None);
    assert_eq!(day_bound("", 0, false), None);
}

#[test]
fn deliveries_and_signals_read_as_words() {
    let d = |kind: &str, state: &str, attempts: u32| DeliveryRow {
        key: "k".to_owned(),
        kind: kind.to_owned(),
        state: state.to_owned(),
        attempts,
    };
    assert_eq!(
        delivery_line(&d("webhook", "done", 1)),
        "Webhook: delivered after 1 try"
    );
    assert_eq!(
        delivery_line(&d("plugin:mail/send", "dead", 5)),
        "Plugin action mail/send: gave up after 5 tries"
    );
    assert!(delivery_line(&d("webhook", "held", 0)).starts_with("Webhook: held"));
    assert_eq!(signal_text("odd_thing"), "odd thing");
}
