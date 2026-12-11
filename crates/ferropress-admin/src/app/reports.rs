//! Reports: the outcome of a write whose screen is no longer shown.
//!
//! A screen shows its own writes' outcomes inline (a notice, the "Saved" toast). But a
//! person may press Save and move on before the server answers: to another settings
//! target, another menu, another view. That answer still has to reach them, above all
//! a refusal, or they leave believing it was saved (issue #95). So a screen whose
//! answer arrives once it is gone hands it here instead, worded to name what it was
//! about ("Callout settings were not saved: …"), and the app shows it over whichever
//! view is open now.
//!
//! A failure stays until the person dismisses it; a success goes by itself after a
//! moment, as the "Saved" toast does. A report belongs to the person signed in when
//! it came, so it never shows to someone else signing in on the same page (nor over
//! the login screen), and an answer that arrives with nobody signed in has nobody to
//! tell.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::UserDto;

/// How long a success report stays.
const DONE_MS: u32 = 4000;

/// One outcome on show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Report {
    id: u64,
    /// The person it is for (their user id).
    user: u64,
    pub(super) text: String,
    /// A refusal or error (stays until dismissed), not a success.
    pub(super) failed: bool,
}

/// The reports on show. All signals, so it is `Copy`; one for the whole app.
#[derive(Clone, Copy)]
pub(super) struct Reports {
    items: Signal<Vec<Report>>,
    next: Signal<u64>,
    /// Who is signed in (the app's own signal).
    me_user: Signal<Option<UserDto>>,
}

impl Default for Reports {
    fn default() -> Self {
        Reports::new(Signal::new(None))
    }
}

impl Reports {
    /// Reports for whoever `me_user` says is signed in.
    pub(super) fn new(me_user: Signal<Option<UserDto>>) -> Self {
        Reports {
            items: Signal::new(Vec::new()),
            next: Signal::new(0),
            me_user,
        }
    }

    /// The signed-in person's user id.
    fn signed_in(self) -> Option<u64> {
        self.me_user.with(|u| u.as_ref().map(|u| u.id))
    }

    /// Report a write that failed. It stays until dismissed.
    pub(super) fn failed(self, text: String) {
        self.push(text, true);
    }

    /// Report a write that succeeded. It goes by itself after a moment.
    pub(super) fn done(self, text: String) {
        let Some(id) = self.push(text, false) else {
            return;
        };
        spawn_local(async move {
            TimeoutFuture::new(DONE_MS).await;
            if self.items.is_alive() {
                self.dismiss(id);
            }
        });
    }

    /// Put `text` on show for the person signed in; returns its id (`None`: nobody is
    /// signed in to tell).
    fn push(self, text: String, failed: bool) -> Option<u64> {
        let user = self.signed_in()?;
        self.next.update(|n| *n += 1);
        let id = self.next.get();
        self.items.update(|items| {
            items.push(Report {
                id,
                user,
                text,
                failed,
            })
        });
        Some(id)
    }

    /// Take report `id` off show (gone already: nothing).
    fn dismiss(self, id: u64) {
        self.items.update(|items| items.retain(|r| r.id != id));
    }

    /// Every report the signed-in person sees, oldest first.
    #[cfg(test)]
    pub(super) fn shown(self) -> Vec<Report> {
        let mut all = self.of_kind(true);
        all.extend(self.of_kind(false));
        all
    }

    /// The signed-in person's reports of one kind, oldest first.
    fn of_kind(self, failed: bool) -> Vec<Report> {
        let user = self.signed_in();
        self.items.with(|items| {
            items
                .iter()
                .filter(|r| r.failed == failed && Some(r.user) == user)
                .cloned()
                .collect()
        })
    }
}

/// Quote a name the person gave something, as the admin's messages do.
pub(super) fn quoted(name: &str) -> String {
    format!("\u{201c}{name}\u{201d}")
}

/// The reports, over whichever view is open. Mount it once, at the app root.
///
/// Two live regions, present from the start so a report added later is spoken: the
/// failures in an alert (announced at once), the successes in a polite status.
#[component]
pub(super) fn reports_view(reports: Reports) -> NodeHandle {
    rsx! {
        div { class: "reports",
            div { class: "reports__list", role: "alert",
                for r in reports.of_kind(true) {
                    div { key: r.id, class: "report report--failed",
                        span { class: "report__text", {r.text.clone()} }
                        button {
                            class: "report__close",
                            r#type: "button",
                            aria-label: "Dismiss this message",
                            onclick: {
                                let id = r.id;
                                move || reports.dismiss(id)
                            },
                            "\u{00D7}"
                        }
                    }
                }
            }
            div { class: "reports__list", role: "status",
                for r in reports.of_kind(false) {
                    div { key: r.id, class: "report",
                        span { class: "regmark", style: "font-size:.85rem", "\u{2295}" }
                        span { class: "report__text", {r.text.clone()} }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: u64) -> Option<UserDto> {
        Some(UserDto {
            id,
            username: format!("u{id}"),
            display_name: String::new(),
            role: "administrator".to_owned(),
        })
    }

    fn signed_in_as(id: u64) -> Reports {
        Reports::new(Signal::new(user(id)))
    }

    #[test]
    fn a_failure_stays_until_dismissed_and_only_it_goes() {
        let reports = signed_in_as(1);
        let first = reports
            .push("A were not saved: no".to_owned(), true)
            .unwrap();
        let second = reports
            .push("B were not saved: no".to_owned(), true)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(reports.of_kind(true).len(), 2);

        reports.dismiss(first);
        let left = reports.of_kind(true);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].text, "B were not saved: no");

        // Dismissing one already gone changes nothing.
        reports.dismiss(first);
        assert_eq!(reports.of_kind(true).len(), 1);
    }

    #[test]
    fn failures_and_successes_are_listed_apart() {
        let reports = signed_in_as(1);
        reports.push("saved".to_owned(), false);
        reports.push("refused".to_owned(), true);
        let failed: Vec<String> = reports.of_kind(true).into_iter().map(|r| r.text).collect();
        let done: Vec<String> = reports.of_kind(false).into_iter().map(|r| r.text).collect();
        assert_eq!(failed, ["refused"]);
        assert_eq!(done, ["saved"]);
    }

    /// A report is the signed-in person's own: not shown over the login screen, nor to
    /// someone else signing in on the same page; and an answer with nobody signed in is
    /// not kept for whoever signs in next.
    #[test]
    fn a_report_shows_only_to_the_person_it_came_for() {
        let reports = signed_in_as(1);
        reports.push("Site settings were not saved: no".to_owned(), true);

        reports.me_user.set(None);
        assert!(reports.of_kind(true).is_empty(), "signed out");
        assert_eq!(reports.push("late".to_owned(), true), None);

        reports.me_user.set(user(2));
        assert!(reports.of_kind(true).is_empty(), "someone else signed in");

        reports.me_user.set(user(1));
        let back: Vec<String> = reports.of_kind(true).into_iter().map(|r| r.text).collect();
        assert_eq!(back, ["Site settings were not saved: no"]);
    }

    #[test]
    fn names_are_quoted() {
        assert_eq!(quoted("Main"), "\u{201c}Main\u{201d}");
    }
}
