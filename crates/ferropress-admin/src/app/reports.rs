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
//! moment, as the "Saved" toast does.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// How long a success report stays.
const DONE_MS: u32 = 4000;

/// One outcome on show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Report {
    id: u64,
    pub(super) text: String,
    /// A refusal or error (stays until dismissed), not a success.
    pub(super) failed: bool,
}

/// The reports on show. All signals, so it is `Copy`; one for the whole app.
#[derive(Clone, Copy)]
pub(super) struct Reports {
    items: Signal<Vec<Report>>,
    next: Signal<u64>,
}

impl Default for Reports {
    fn default() -> Self {
        Reports {
            items: Signal::new(Vec::new()),
            next: Signal::new(0),
        }
    }
}

impl Reports {
    /// Report a write that failed. It stays until dismissed.
    pub(super) fn failed(self, text: String) {
        self.push(text, true);
    }

    /// Report a write that succeeded. It goes by itself after a moment.
    pub(super) fn done(self, text: String) {
        let id = self.push(text, false);
        spawn_local(async move {
            TimeoutFuture::new(DONE_MS).await;
            if self.items.is_alive() {
                self.dismiss(id);
            }
        });
    }

    /// Put `text` on show; returns its id.
    fn push(self, text: String, failed: bool) -> u64 {
        self.next.update(|n| *n += 1);
        let id = self.next.get();
        self.items
            .update(|items| items.push(Report { id, text, failed }));
        id
    }

    /// Take report `id` off show (gone already: nothing).
    fn dismiss(self, id: u64) {
        self.items.update(|items| items.retain(|r| r.id != id));
    }

    /// The reports on show of one kind, oldest first.
    fn of_kind(self, failed: bool) -> Vec<Report> {
        self.items.with(|items| {
            items
                .iter()
                .filter(|r| r.failed == failed)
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
                            aria-label: "Dismiss",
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

    #[test]
    fn a_failure_stays_until_dismissed_and_only_it_goes() {
        let reports = Reports::default();
        let first = reports.push("A were not saved: no".to_owned(), true);
        let second = reports.push("B were not saved: no".to_owned(), true);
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
        let reports = Reports::default();
        reports.push("saved".to_owned(), false);
        reports.push("refused".to_owned(), true);
        let failed: Vec<String> = reports.of_kind(true).into_iter().map(|r| r.text).collect();
        let done: Vec<String> = reports.of_kind(false).into_iter().map(|r| r.text).collect();
        assert_eq!(failed, ["refused"]);
        assert_eq!(done, ["saved"]);
    }

    #[test]
    fn names_are_quoted() {
        assert_eq!(quoted("Main"), "\u{201c}Main\u{201d}");
    }
}
