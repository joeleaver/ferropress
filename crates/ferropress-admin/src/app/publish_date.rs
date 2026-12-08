//! The editor's publish date, WordPress-style: "Publish: Immediately", or a chosen
//! date and time — in the past to backdate the entry, in the future to schedule it
//! (the Save button then reads "Schedule").
//!
//! **Time zone.** Dates are shown and chosen as wall-clock times in the SITE's time
//! zone (`site.timezone`, named next to the control), never the browser's: the
//! server converts them (`ferropress-http`'s `admin::publish_date`). The zone comes
//! with the session (`/admin/api/me`, login) and with every loaded or saved entry.
//!
//! **What a save sends.** Only a date the author touched: an untouched control leaves
//! `publish_date` out of the body, so the stored date is kept exactly (to the second,
//! though the control shows minutes). The server decides the resulting status — a
//! publish dated in the future is stored `scheduled` — and the editor shows what it
//! stored.
//!
//! No rinch component picks dates or times (rinch 578b6b8a), so the control is the
//! browser's own `<input type="datetime-local">`.

use rinch::prelude::*;
use wasm_bindgen::JsCast;

use super::editor_fields::{self, EditorField, PUBLISH_DATE_ID};
use super::{EditorCtx, api, focus_field};

/// The editor's publish-date state. `Copy`, like the rest of [`EditorCtx`].
#[derive(Clone, Copy)]
pub(super) struct PublishDate {
    /// The date as the control holds it: `None` is "Immediately"; `Some` is a site
    /// wall-clock (`YYYY-MM-DDTHH:MM[:SS]`), or `Some("")` while the author has the
    /// control's fields half-filled.
    pub chosen: Signal<Option<String>>,
    /// Whether the author changed the date since it was loaded or last saved.
    pub touched: Signal<bool>,
    /// Bumped by every edit, so a save that lands after a later edit leaves that
    /// edit alone (see [`settle`]).
    pub edits: Signal<u64>,
}

impl PublishDate {
    pub(super) fn new() -> Self {
        Self {
            chosen: Signal::new(None),
            touched: Signal::new(false),
            edits: Signal::new(0),
        }
    }

    /// Show the date an entry was loaded or saved with, untouched.
    pub(super) fn seed(self, stored: Option<String>) {
        self.chosen.set(stored);
        self.touched.set(false);
    }

    /// The author changed the date.
    fn edit(self, chosen: Option<String>) {
        self.chosen.set(chosen);
        self.touched.set(true);
        self.edits.update(|n| *n += 1);
    }
}

/// What one save read of the date, for [`settle`] and the request body.
pub(super) struct DateSent {
    /// The request's `publish_date`.
    pub field: api::DateSend,
    /// The status the save asked for.
    status: String,
    /// [`PublishDate::edits`] when it was read.
    edits: u64,
}

/// Read the date a save sends, or refuse a half-filled one on the field (the server
/// would refuse it too; this says why in the editor's words).
pub(super) fn begin(ectx: EditorCtx) -> Result<DateSent, String> {
    let date = ectx.publish;
    let chosen = date.chosen.get();
    if date.touched.get() && chosen.as_deref() == Some("") {
        return Err(
            "Enter the whole publish date and time, or choose Publish immediately.".to_owned(),
        );
    }
    Ok(DateSent {
        field: wire_value(date.touched.get(), chosen),
        status: ectx.status.get(),
        edits: date.edits.get(),
    })
}

/// The request field for a date that is `touched` (or not) and holds `chosen`.
pub(super) fn wire_value(touched: bool, chosen: Option<String>) -> api::DateSend {
    touched.then_some(chosen)
}

/// What a landed save stored, from its response.
pub(super) struct DateSaved {
    pub status: String,
    pub publish_date: Option<String>,
    pub timezone: String,
}

/// A save landed on the entry still open: show the status and date the server
/// stored — unless the author changed that field again while the save was in flight,
/// in which case their newer edit stays.
pub(super) fn settle(ectx: EditorCtx, sent: &DateSent, saved: DateSaved) {
    remember_zone(ectx, saved.timezone);
    if !saved.status.is_empty() && ectx.status.get() == sent.status {
        ectx.status.set(saved.status);
    }
    if ectx.publish.edits.get() == sent.edits {
        ectx.publish.seed(saved.publish_date);
    }
}

/// Seed the date of an entry just opened.
pub(super) fn seed_loaded(ectx: EditorCtx, publish_date: Option<String>, timezone: String) {
    remember_zone(ectx, timezone);
    ectx.publish.seed(publish_date);
}

/// Keep the site zone a response named (an older server sends none).
fn remember_zone(ectx: EditorCtx, timezone: String) {
    if !timezone.is_empty() {
        ectx.auth.site_timezone.set(timezone);
    }
}

/// Whether `role` may choose a publish date: the roles that may publish (the server
/// enforces it per entry).
pub(super) fn can_choose_date(role: Option<&str>) -> bool {
    matches!(role, Some("author" | "editor" | "administrator"))
}

/// Whether "Publish immediately" is offered for an entry in `status`. A live entry's
/// date is when it went live; clearing it would only re-date it to now.
fn offers_immediately(status: &str) -> bool {
    !matches!(status, "published" | "private")
}

/// Whether `chosen` (a site wall-clock) is later than `now` (the same clock, now).
/// Both are `YYYY-MM-DDTHH:MM[:SS]`, which order as text once both carry seconds.
pub(super) fn is_future(chosen: &str, now: &str) -> bool {
    !chosen.is_empty() && with_seconds(chosen) > with_seconds(now)
}

fn with_seconds(local: &str) -> String {
    if local.len() == 16 {
        format!("{local}:00")
    } else {
        local.to_owned()
    }
}

/// The Save button's label: "Schedule" when a save would schedule the entry (a
/// publish dated in the future), else "Save".
pub(super) fn save_label(status: &str, chosen: Option<&str>, now: &str) -> &'static str {
    let publishing = matches!(status, "published" | "scheduled");
    match chosen {
        Some(date) if publishing && is_future(date, now) => "Schedule",
        _ => "Save",
    }
}

/// The open entry's Save label, against the site clock now.
pub(super) fn save_label_now(ectx: EditorCtx) -> &'static str {
    let chosen = ectx.publish.chosen.get();
    let now = now_in_zone(&ectx.auth.site_timezone.get());
    save_label(&ectx.status.get(), chosen.as_deref(), &now)
}

/// The control's value: the chosen wall-clock to the minute (the control's step).
fn input_value(chosen: Option<String>) -> String {
    let chosen = chosen.unwrap_or_default();
    chosen.get(..16).map_or(chosen.clone(), str::to_owned)
}

/// `YYYY-MM-DD HH:MM:SS` as a browser's Swedish locale prints a date — the ISO-like
/// shape — turned into `YYYY-MM-DDTHH:MM:SS`; `None` for any other shape.
pub(super) fn from_sv_locale(printed: &str) -> Option<String> {
    let local = printed.trim().replacen(' ', "T", 1);
    let b = local.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let shaped = b.len() == 19
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'T'
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19);
    shaped.then_some(local)
}

/// Now, as a wall-clock in `zone` (`YYYY-MM-DDTHH:MM:SS`), from the browser's `Intl`
/// data. A zone the browser doesn't know reads as UTC, as the server treats it.
fn now_in_zone(zone: &str) -> String {
    let date = js_sys::Date::new_0();
    in_zone(&date, zone).unwrap_or_else(|| {
        let iso = String::from(date.to_iso_string());
        iso.get(..19).unwrap_or(&iso).to_owned()
    })
}

fn in_zone(date: &js_sys::Date, zone: &str) -> Option<String> {
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"timeZone".into(), &zone.into()).ok()?;
    js_sys::Reflect::set(&options, &"hourCycle".into(), &"h23".into()).ok()?;
    // Called through `Function::call2`, which catches the RangeError an unknown zone
    // throws (`Date::to_locale_string` would abort on it).
    let print = js_sys::Reflect::get(date, &"toLocaleString".into())
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let printed = print.call2(date, &"sv-SE".into(), &options).ok()?;
    from_sv_locale(&printed.as_string()?)
}

/// The Publish date field: "Immediately" with a Set date button, or the date/time
/// control (before the entry is live, with "Publish immediately"), then a line
/// naming the site zone and what a future date does.
#[component]
pub(super) fn publish_date_field(ectx: EditorCtx) -> NodeHandle {
    let date = ectx.publish;
    let status = ectx.status;
    let auth = ectx.auth;
    let allowed = move || can_choose_date(auth.me_user.get().as_ref().map(|u| u.role.as_str()));
    // Memos, so a branch is rebuilt only when it flips — not on every keystroke,
    // which would drop the focus from the control being typed in.
    let dated = Memo::new(move || date.chosen.get().is_some());
    let reset = Memo::new(move || offers_immediately(&status.get()) && allowed());
    let not_allowed = "Your role can\u{2019}t choose the publish date";
    rsx! {
        div { class: {move || editor_fields::field_class(ectx.invalid, ectx.notice, EditorField::PublishDate, "field")},
            // It names the date input only: undated, the id is on the "Set
            // date" button, which keeps its own name.
            label { class: "field__label",
                r#for: {move || if dated.get() { PUBLISH_DATE_ID } else { "" }},
                "Publish date"
            }
            if dated.get() {
                input {
                    id: PUBLISH_DATE_ID,
                    class: "ctl",
                    r#type: "datetime-local",
                    value: {move || input_value(date.chosen.get())},
                    disabled: {move || !allowed()},
                    title: {move || if allowed() { "" } else { not_allowed }},
                    oninput: move |v: String| date.edit(Some(v)),
                }
                if reset.get() {
                    button {
                        class: "linkbtn",
                        onclick: move || date.edit(None),
                        "Publish immediately"
                    }
                }
            } else {
                div { class: "pubdate",
                    span { class: "pubdate__now", "Immediately" }
                    button {
                        id: PUBLISH_DATE_ID,
                        class: "linkbtn",
                        disabled: {move || !allowed()},
                        title: {move || if allowed() { "" } else { not_allowed }},
                        onclick: move || {
                            let now = now_in_zone(&auth.site_timezone.get());
                            date.edit(Some(input_value(Some(now))));
                            focus_field(PUBLISH_DATE_ID);
                        },
                        "Set date"
                    }
                }
            }
            p { class: "hint", {move || zone_hint(&auth.site_timezone.get())} }
        }
    }
}

/// The line under the publish date: which zone its times are in, and how to
/// schedule the entry.
fn zone_hint(zone: &str) -> String {
    let zone = if zone.is_empty() { "UTC" } else { zone };
    format!(
        "Times are in {zone}, the site\u{2019}s time zone. Publish with a future date to schedule it."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_touched_date_is_sent() {
        assert_eq!(wire_value(false, Some("2020-01-01T00:00".to_owned())), None);
        assert_eq!(wire_value(true, None), Some(None));
        assert_eq!(
            wire_value(true, Some("2020-01-01T00:00".to_owned())),
            Some(Some("2020-01-01T00:00".to_owned()))
        );
    }

    #[test]
    fn a_future_publish_reads_schedule() {
        let now = "2026-07-01T12:00:00";
        assert_eq!(
            save_label("published", Some("2026-07-01T12:01"), now),
            "Schedule"
        );
        assert_eq!(
            save_label("scheduled", Some("2026-07-02T00:00:00"), now),
            "Schedule"
        );
        // Backdated, undated, or not a publish: an ordinary save.
        assert_eq!(
            save_label("published", Some("2020-01-01T00:00"), now),
            "Save"
        );
        assert_eq!(
            save_label("published", Some("2026-07-01T12:00"), now),
            "Save"
        );
        assert_eq!(save_label("published", None, now), "Save");
        assert_eq!(save_label("draft", Some("2027-01-01T00:00"), now), "Save");
        assert_eq!(save_label("published", Some(""), now), "Save");
    }

    #[test]
    fn the_seconds_of_a_stored_date_count() {
        assert!(is_future("2026-07-01T12:00:01", "2026-07-01T12:00:00"));
        assert!(!is_future("2026-07-01T12:00", "2026-07-01T12:00:00"));
    }

    #[test]
    fn the_control_shows_minutes() {
        assert_eq!(
            input_value(Some("2020-01-02T03:04:05".to_owned())),
            "2020-01-02T03:04"
        );
        assert_eq!(
            input_value(Some("2020-01-02T03:04".to_owned())),
            "2020-01-02T03:04"
        );
        assert_eq!(input_value(None), "");
    }

    #[test]
    fn the_swedish_locale_print_is_read_as_a_wall_clock() {
        assert_eq!(
            from_sv_locale("2026-12-02 09:05:07").as_deref(),
            Some("2026-12-02T09:05:07")
        );
        assert_eq!(from_sv_locale("2/12/2026, 09:05:07"), None);
        assert_eq!(from_sv_locale("2026-12-02 9:05:07"), None);
    }

    #[test]
    fn publish_roles_choose_dates() {
        for role in ["author", "editor", "administrator"] {
            assert!(can_choose_date(Some(role)), "{role}");
        }
        assert!(!can_choose_date(Some("contributor")));
        assert!(!can_choose_date(None));
    }

    #[test]
    fn the_hint_names_the_site_zone() {
        assert_eq!(
            zone_hint("Europe/London"),
            "Times are in Europe/London, the site\u{2019}s time zone. Publish with a future date to schedule it."
        );
        // No zone known yet: the server treats that as UTC.
        assert!(zone_hint("").starts_with("Times are in UTC,"));
    }

    #[test]
    fn a_live_entry_offers_no_publish_immediately() {
        assert!(!offers_immediately("published"));
        assert!(!offers_immediately("private"));
        assert!(offers_immediately("scheduled"));
        assert!(offers_immediately("draft"));
    }
}
