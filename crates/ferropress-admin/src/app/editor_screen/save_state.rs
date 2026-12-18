//! Whether the open entry has changes the server doesn't have yet, and the top
//! bar's saved-state line that says so (`design/revamp/editor.html`'s
//! `.savestate`): "Not saved yet", "Unsaved changes", "Saving…" or "Saved 2m ago".
//!
//! The line is derived, never stamped: the editor keeps a [`Snapshot`] of the
//! entry as the server last had it (when it was opened or last saved) and compares
//! the live fields and document against it. Nothing says "Saved" unless what is on
//! screen is what was stored.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use rinch_editor_core::Node;
use wasm_bindgen_futures::spawn_local;

use super::super::page_editor::PageMeta;
use super::super::{EntityKind, api};
use super::EditorCtx;

/// Every field a save sends, as plain values, so two moments compare with `==`.
#[derive(Clone, PartialEq, Debug, Default)]
pub(in crate::app) struct Fields {
    pub(in crate::app) title: String,
    pub(in crate::app) slug: String,
    pub(in crate::app) status: String,
    pub(in crate::app) featured: Option<u64>,
    /// The publish-date control's value (`None` is "Immediately").
    pub(in crate::app) publish_date: Option<String>,
    pub(in crate::app) excerpt: String,
    /// Whether the entry takes new comments.
    pub(in crate::app) comments_open: bool,
    /// A post's assigned term ids, sorted.
    pub(in crate::app) terms: Vec<u64>,
    /// A post's new inline tags, and the text still in its tag inputs, sorted.
    pub(in crate::app) new_tags: Vec<(String, String)>,
    /// A page's parent, order and template.
    pub(in crate::app) page: Option<(Option<u64>, String, String)>,
}

/// The entry at one moment: its fields and its document.
#[derive(Clone, PartialEq)]
pub(in crate::app) struct Snapshot {
    pub(in crate::app) fields: Fields,
    pub(in crate::app) doc: Node,
}

/// The saved-state signals. `Copy`, carried in [`EditorCtx`].
#[derive(Clone, Copy)]
pub(in crate::app) struct SaveState {
    /// The entry as the server last had it; `None` while no entry is open.
    pub(in crate::app) baseline: Signal<Option<Snapshot>>,
    /// When the server last stored it (epoch ms), as the server reported.
    pub(in crate::app) saved_at: Signal<Option<i64>>,
    /// Its public address as stored (`/hello-world`), for the permalink line.
    pub(in crate::app) permalink: Signal<Option<String>>,
    /// The clock the "Saved 2m ago" line reads, moved on every half minute.
    pub(in crate::app) now: Signal<i64>,
    /// A page's parent, order and template, which a save sends too.
    pub(in crate::app) page: PageMeta,
}

/// How often the relative time in the line moves on.
const CLOCK_MS: u32 = 30_000;

impl SaveState {
    /// The signals, and the clock that keeps "Saved 2m ago" current. `page` is
    /// the editor's page fields.
    pub(in crate::app) fn new(page: PageMeta) -> Self {
        let now = Signal::new(js_sys::Date::now() as i64);
        spawn_local(async move {
            loop {
                TimeoutFuture::new(CLOCK_MS).await;
                now.set(js_sys::Date::now() as i64);
            }
        });
        SaveState {
            baseline: Signal::new(None),
            saved_at: Signal::new(None),
            permalink: Signal::new(None),
            now,
            page,
        }
    }
}

/// The live fields of the open entry. The page fields count for a page only.
pub(in crate::app) fn fields(ectx: EditorCtx) -> Fields {
    let meta = ectx.save_state.page;
    let page = matches!(ectx.kind.get(), EntityKind::Page);
    let mut terms: Vec<u64> = Vec::new();
    let mut new_tags: Vec<(String, String)> = Vec::new();
    if !page {
        terms = ectx.terms.selected_ids.get().into_iter().collect();
        terms.sort_unstable();
        new_tags = ectx
            .terms
            .staged
            .get()
            .into_iter()
            .map(|s| (s.taxonomy, s.name))
            .chain(
                ectx.terms
                    .tag_buffer
                    .get()
                    .into_iter()
                    .filter(|(_, text)| !text.trim().is_empty()),
            )
            .collect();
        new_tags.sort();
    }
    Fields {
        title: ectx.title.get(),
        slug: ectx.slug.get(),
        status: ectx.status.get(),
        featured: ectx.featured.get().map(|f| f.id),
        publish_date: ectx.publish.chosen.get(),
        excerpt: ectx.excerpt.get(),
        comments_open: ectx.comments_open.get(),
        terms,
        new_tags,
        page: page.then(|| {
            (
                meta.parent.get(),
                meta.menu_order.get(),
                meta.template.get(),
            )
        }),
    }
}

/// The open entry as it is now.
pub(in crate::app) fn snapshot(ectx: EditorCtx) -> Snapshot {
    Snapshot {
        fields: fields(ectx),
        doc: ectx.editor.get().doc(),
    }
}

/// The entry on screen is what the server has (just opened, or a new one just
/// started): take it as the baseline. `saved_at` and `permalink` are what the
/// server said, `None` for an entry it doesn't have yet.
pub(in crate::app) fn mark_clean(
    ectx: EditorCtx,
    saved_at: Option<i64>,
    permalink: Option<String>,
) {
    let state = ectx.save_state;
    state.baseline.set(Some(snapshot(ectx)));
    state.saved_at.set(saved_at);
    state.permalink.set(permalink);
}

/// A save landed on the open entry. `sent` is the entry as it was sent and
/// `unchanged` whether it still was when the answer came (read before the answer
/// settled the slug, date and terms). Unchanged, the settled entry is the new
/// baseline; edited meanwhile, the baseline is what was sent, so those edits still
/// show as unsaved.
pub(in crate::app) fn mark_saved(
    ectx: EditorCtx,
    sent: Snapshot,
    unchanged: bool,
    saved_at: Option<i64>,
    permalink: String,
) {
    let state = ectx.save_state;
    let baseline = if unchanged { snapshot(ectx) } else { sent };
    state.baseline.set(Some(baseline));
    state.saved_at.set(saved_at);
    state.permalink.set(Some(permalink));
}

/// The entry left the editor: nothing is open to be unsaved.
pub(in crate::app) fn forget(ectx: EditorCtx) {
    ectx.save_state.baseline.set(None);
    ectx.save_state.saved_at.set(None);
    ectx.save_state.permalink.set(None);
}

/// Whether the open entry differs from what the server has. Reactive callers must
/// also read the editor's change tick: the document isn't a signal.
pub(in crate::app) fn is_dirty(ectx: EditorCtx) -> bool {
    let Some(baseline) = ectx.save_state.baseline.get() else {
        return false;
    };
    baseline.fields != fields(ectx) || baseline.doc != ectx.editor.get().doc()
}

/// The saved-state line: its modifier class and its words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Shown {
    NotSavedYet,
    Unsaved,
    Saving,
    Saved,
}

impl Shown {
    pub(in crate::app) fn class(self) -> &'static str {
        match self {
            Shown::NotSavedYet => "savestate savestate--new",
            Shown::Unsaved => "savestate savestate--dirty",
            Shown::Saving => "savestate savestate--saving",
            Shown::Saved => "savestate",
        }
    }
}

/// Which line to show: a save in flight first; then an entry the server doesn't
/// have; then unsaved edits; otherwise saved.
pub(in crate::app) fn shown(saving: bool, is_new: bool, dirty: bool) -> Shown {
    if saving {
        Shown::Saving
    } else if is_new {
        Shown::NotSavedYet
    } else if dirty {
        Shown::Unsaved
    } else {
        Shown::Saved
    }
}

/// The words of the line. A saved entry says when, from the server's own time;
/// without one it says only that nothing is unsaved.
pub(in crate::app) fn words(shown: Shown, saved_at: Option<i64>, now: i64) -> String {
    match shown {
        Shown::NotSavedYet => "Not saved yet".to_owned(),
        Shown::Unsaved => "Unsaved changes".to_owned(),
        Shown::Saving => "Saving\u{2026}".to_owned(),
        Shown::Saved => match saved_at {
            Some(_) => format!("Saved {}", api::fmt_relative_from(saved_at, now)),
            None => "No unsaved changes".to_owned(),
        },
    }
}

/// The question before leaving an entry with unsaved changes.
pub(in crate::app) fn leave_question(title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        "Leave without saving? Your changes will be lost.".to_owned()
    } else {
        format!("Leave without saving? Your changes to \u{201C}{title}\u{201D} will be lost.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_in_flight_wins_then_new_then_dirty() {
        assert_eq!(shown(true, true, true), Shown::Saving);
        assert_eq!(shown(false, true, false), Shown::NotSavedYet);
        assert_eq!(shown(false, true, true), Shown::NotSavedYet);
        assert_eq!(shown(false, false, true), Shown::Unsaved);
        assert_eq!(shown(false, false, false), Shown::Saved);
    }

    #[test]
    fn saved_says_when_from_the_servers_time() {
        let now = 10 * 60_000;
        assert_eq!(words(Shown::Saved, Some(now - 1000), now), "Saved just now");
        assert_eq!(
            words(Shown::Saved, Some(now - 5 * 60_000), now),
            "Saved 5m ago"
        );
        assert_eq!(words(Shown::Saved, None, now), "No unsaved changes");
        assert_eq!(words(Shown::Unsaved, Some(now), now), "Unsaved changes");
        assert_eq!(words(Shown::NotSavedYet, None, now), "Not saved yet");
        assert_eq!(words(Shown::Saving, None, now), "Saving\u{2026}");
    }

    #[test]
    fn each_line_has_its_dot() {
        assert_eq!(Shown::Saved.class(), "savestate");
        assert!(Shown::Unsaved.class().ends_with("savestate--dirty"));
        assert!(Shown::NotSavedYet.class().ends_with("savestate--new"));
        assert!(Shown::Saving.class().ends_with("savestate--saving"));
    }

    #[test]
    fn fields_compare_by_value() {
        let a = Fields {
            title: "Hello".into(),
            terms: vec![1, 2],
            ..Fields::default()
        };
        let mut b = a.clone();
        assert_eq!(a, b);
        b.excerpt = "A summary".into();
        assert_ne!(a, b);
        let mut c = a.clone();
        c.comments_open = !a.comments_open;
        assert_ne!(a, c, "closing comments is an unsaved change");
    }

    #[test]
    fn the_leave_question_names_the_entry() {
        assert!(leave_question("Hello").contains("\u{201C}Hello\u{201D}"));
        assert!(!leave_question("  ").contains('\u{201C}'));
    }
}
