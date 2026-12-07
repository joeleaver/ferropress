//! The editor's open files, as plain data: which are open, which one shows,
//! the text each had when it was last read or saved, and the text it has now.
//! The rinch-ce `EditorDocument` behind each tab lives beside this in the
//! screen (it is not plain data); its text is copied in on every change, so
//! "unsaved", the save body and closing are all decided here, and tested.

use crate::api::themes::{FileWrite, WriteFiles};

/// One open file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tab {
    pub(crate) path: String,
    /// The text as last read from, or saved to, the draft.
    pub(crate) saved: String,
    /// The text in the editor now.
    pub(crate) text: String,
}

impl Tab {
    pub(crate) fn is_dirty(&self) -> bool {
        self.text != self.saved
    }
}

/// The open files, in tab order, and the one showing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tabs {
    pub(crate) open: Vec<Tab>,
    pub(crate) active: Option<String>,
}

impl Tabs {
    pub(crate) fn get(&self, path: &str) -> Option<&Tab> {
        self.open.iter().find(|t| t.path == path)
    }

    pub(crate) fn is_open(&self, path: &str) -> bool {
        self.get(path).is_some()
    }

    /// Open `path` with the text just read (a new tab at the end), or show it if
    /// it is open already (its text kept: a second click never drops edits).
    pub(crate) fn open(&mut self, path: &str, text: String) {
        if !self.is_open(path) {
            self.open.push(Tab {
                path: path.to_owned(),
                saved: text.clone(),
                text,
            });
        }
        self.active = Some(path.to_owned());
    }

    /// Close `path`. When it was showing, its right-hand neighbour shows (else
    /// its left-hand one, else nothing).
    pub(crate) fn close(&mut self, path: &str) {
        let Some(index) = self.open.iter().position(|t| t.path == path) else {
            return;
        };
        self.open.remove(index);
        if self.active.as_deref() == Some(path) {
            self.active = self
                .open
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|i| self.open.get(i)))
                .map(|t| t.path.clone());
        }
    }

    /// The editor's text for `path` changed.
    pub(crate) fn set_text(&mut self, path: &str, text: String) {
        if let Some(tab) = self.open.iter_mut().find(|t| t.path == path) {
            tab.text = text;
        }
    }

    /// The files with unsaved edits.
    pub(crate) fn dirty(&self) -> Vec<&Tab> {
        self.open.iter().filter(|t| t.is_dirty()).collect()
    }

    pub(crate) fn any_dirty(&self) -> bool {
        self.open.iter().any(Tab::is_dirty)
    }

    /// The draft write that saves every unsaved file, against `draft_version`
    /// (0 starts the draft). `None` when nothing is unsaved.
    pub(crate) fn save_body(&self, draft_version: u64) -> Option<WriteFiles> {
        let files: Vec<FileWrite> = self
            .dirty()
            .into_iter()
            .map(|t| FileWrite::text(t.path.clone(), t.text.clone()))
            .collect();
        (!files.is_empty()).then_some(WriteFiles {
            draft_version,
            files,
        })
    }

    /// A save of `sent` landed: each of those files is saved as the text that
    /// was sent. A tab typed in since keeps its newer text, and stays unsaved.
    pub(crate) fn mark_saved(&mut self, sent: &WriteFiles) {
        for file in &sent.files {
            if let (Some(tab), Some(content)) = (
                self.open.iter_mut().find(|t| t.path == file.path),
                &file.content,
            ) {
                tab.saved = content.clone();
            }
        }
    }

    /// The draft was reloaded: `path`'s text there is `text`. An unedited tab
    /// takes it; an edited one keeps what was typed (so it can be copied back)
    /// and is compared against the new text.
    pub(crate) fn reloaded(&mut self, path: &str, text: String) {
        if let Some(tab) = self.open.iter_mut().find(|t| t.path == path) {
            if !tab.is_dirty() {
                tab.text = text.clone();
            }
            tab.saved = text;
        }
    }

    /// `path` is now `text` and nothing typed survives (the draft was
    /// discarded or published): the tab shows it, saved.
    pub(crate) fn replace(&mut self, path: &str, text: String) {
        if let Some(tab) = self.open.iter_mut().find(|t| t.path == path) {
            tab.text = text.clone();
            tab.saved = text;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(paths: &[&str]) -> Tabs {
        let mut t = Tabs::default();
        for p in paths {
            t.open(p, format!("{p} text"));
        }
        t
    }

    #[test]
    fn opening_adds_a_tab_once_and_shows_it() {
        let mut t = tabs(&["a.html", "b.html"]);
        assert_eq!(t.active.as_deref(), Some("b.html"));
        t.set_text("a.html", "edited".into());
        t.open("a.html", "fresh from the server".into());
        assert_eq!(t.open.len(), 2);
        assert_eq!(t.active.as_deref(), Some("a.html"));
        assert_eq!(t.get("a.html").unwrap().text, "edited");
    }

    #[test]
    fn closing_the_shown_tab_shows_a_neighbour() {
        let mut t = tabs(&["a", "b", "c"]);
        t.active = Some("b".into());
        t.close("b");
        assert_eq!(t.active.as_deref(), Some("c"));
        t.close("c");
        assert_eq!(t.active.as_deref(), Some("a"));
        t.close("a");
        assert_eq!(t.active, None);
        t.close("missing");
        assert!(t.open.is_empty());
    }

    #[test]
    fn closing_another_tab_keeps_the_shown_one() {
        let mut t = tabs(&["a", "b"]);
        t.close("a");
        assert_eq!(t.active.as_deref(), Some("b"));
    }

    #[test]
    fn save_sends_only_unsaved_files_and_marks_what_was_sent() {
        let mut t = tabs(&["a", "b", "c"]);
        assert_eq!(t.save_body(4), None);
        t.set_text("a", "A1".into());
        t.set_text("c", "C1".into());
        let body = t.save_body(4).unwrap();
        assert_eq!(body.draft_version, 4);
        let sent: Vec<(&str, Option<&str>)> = body
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.content.as_deref()))
            .collect();
        assert_eq!(sent, vec![("a", Some("A1")), ("c", Some("C1"))]);
        // Typed in `c` while the save was in flight.
        t.set_text("c", "C2".into());
        t.mark_saved(&body);
        assert!(!t.get("a").unwrap().is_dirty());
        assert!(t.get("c").unwrap().is_dirty());
        assert_eq!(t.get("c").unwrap().saved, "C1");
        assert!(t.any_dirty());
    }

    #[test]
    fn a_reload_keeps_typed_text_and_refreshes_untouched_tabs() {
        let mut t = tabs(&["a", "b"]);
        t.set_text("a", "mine".into());
        t.reloaded("a", "theirs".into());
        t.reloaded("b", "theirs b".into());
        assert_eq!(t.get("a").unwrap().text, "mine");
        assert_eq!(t.get("a").unwrap().saved, "theirs");
        assert_eq!(t.get("b").unwrap().text, "theirs b");
        assert!(!t.get("b").unwrap().is_dirty());
        t.replace("a", "discarded".into());
        assert_eq!(t.get("a").unwrap().text, "discarded");
        assert!(!t.any_dirty());
    }
}
