//! What the conflicts screen does: bring the new files into the draft, give a
//! conflict a side (or change it), use or edit the proposed merge, check an older
//! version, validate, and hand the publish to the editor.

use wasm_bindgen_futures::spawn_local;

use super::super::route::ThemeRoute;
use ferropress_core::theme_conflict_markers::markers_left;

use super::merge_view::{edit_start, with_line_endings};
use super::model::Side;
use super::{Checked, ConflictsState, OlderChoice};
use crate::api::themes::{
    self as api, At, FileWrite, Keep, RebaseDraft, Resolution, ResolveConflicts, ThemeError,
    WriteFiles,
};

impl ConflictsState {
    /// Rebase the draft onto the waiting deploy's files.
    pub(super) fn bring_in(self) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.rebase_error.set(String::new());
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let body = RebaseDraft {
                onto_live: true,
                ..RebaseDraft::default()
            };
            let result = api::rebase(&id, &body).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(_) => self.reload(),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.rebase_error.set(message);
                    }
                }
            }
        });
    }

    /// Give a conflict a side, or change the side it has. The draft keeps an open
    /// or resolved conflict's sides, so the server resolves it (again) exactly; a
    /// conflict the draft doesn't hold (its rebase settled it) has that side's
    /// version written instead.
    pub(super) fn resolve(self, path: String, keep: Keep) {
        let Some((kept, ours, theirs)) = self.conflicts.with(|c| {
            c.iter()
                .find(|c| c.path == path)
                .map(|c| (c.kept, c.ours.clone(), c.theirs.clone()))
        }) else {
            return;
        };
        if !kept {
            let side = if keep == Keep::Theirs { theirs } else { ours };
            let write = write_of(&path, &side);
            self.act(path, move |id, version| write_one(id, version, write));
            return;
        }
        self.act(path.clone(), move |id, version| async move {
            let body = ResolveConflicts {
                draft_version: version,
                resolutions: vec![Resolution { path, keep }],
            };
            api::resolve_conflicts(&id, &body).await.map(|_| ())
        });
    }

    /// Write the proposed merge of `path` as it is (a clean one): the draft then
    /// holds it, which resolves the file as edited.
    pub(super) fn use_merge(self, path: String) {
        let Some(text) = self.conflicts.with(|c| {
            c.iter()
                .find(|c| c.path == path)
                .and_then(|c| c.merged.as_ref())
                .filter(|m| m.conflicts == 0)
                .map(|m| m.content.clone())
        }) else {
            return;
        };
        let write = FileWrite::text(&path, text);
        self.act(path, move |id, version| write_one(id, version, write));
    }

    /// Open the merge of `path` to edit (only one at a time): the version written for it
    /// earlier, if the draft holds one, else the proposal.
    pub(super) fn edit_merge(self, path: String) {
        let text = self.conflicts.with(|c| {
            c.iter()
                .find(|c| c.path == path)
                .and_then(|c| Some(edit_start(&c.merged.as_ref()?.content, c.edited.as_deref())))
        });
        if let Some(text) = text {
            self.notice.set(String::new());
            self.merging.set(Some((path, text)));
        }
    }

    /// Stop editing the merge, dropping the edit.
    pub(super) fn cancel_merge(self) {
        self.merging.set(None);
    }

    /// The marker lines the merge being edited still holds (empty when none is).
    pub(super) fn merge_markers(self) -> Vec<usize> {
        let Some((path, text)) = self.merging.get() else {
            return Vec::new();
        };
        self.conflicts.with(|c| {
            c.iter()
                .find(|c| c.path == path)
                .map_or_else(Vec::new, |c| {
                    let side = |s: &Side| s.text_or_empty().unwrap_or("").to_owned();
                    markers_left(&text, &side(&c.ours), &side(&c.theirs))
                })
        })
    }

    /// Write the edited merge to the draft, which resolves the file as edited.
    /// Refused while it still holds conflict markers.
    pub(super) fn save_merge(self) {
        let Some((path, text)) = self.merging.get() else {
            return;
        };
        if !self.merge_markers().is_empty() {
            self.notice
                .set("Delete the conflict markers before saving the merge.".to_owned());
            return;
        }
        let proposal = self.conflicts.with(|c| {
            c.iter()
                .find(|c| c.path == path)
                .and_then(|c| c.merged.as_ref())
                .map(|m| m.content.clone())
                .unwrap_or_default()
        });
        let write = FileWrite::text(&path, with_line_endings(&text, &proposal));
        self.act(path, move |id, version| write_one(id, version, write));
    }

    /// Take the older version the deploy brings, or keep live's.
    pub(super) fn check_older(self, path: String, choice: OlderChoice) {
        let Some((live, older, now)) = self.older.with(|o| {
            o.iter()
                .find(|o| o.path == path)
                .map(|o| (o.live.clone(), o.older.clone(), o.choice))
        }) else {
            return;
        };
        self.older_chosen.update(|c| {
            c.retain(|(p, _)| *p != path);
            c.push((path.clone(), choice));
        });
        // The draft holds the older version until live's is written back, so
        // only a change of side writes.
        let side = match (now, choice) {
            (OlderChoice::KeepLive, OlderChoice::TakeOlder) => older,
            (OlderChoice::Unchecked | OlderChoice::TakeOlder, OlderChoice::KeepLive) => live,
            _ => {
                self.older.update(|o| {
                    if let Some(o) = o.iter_mut().find(|o| o.path == path) {
                        o.choice = choice;
                    }
                });
                return;
            }
        };
        let write = write_of(&path, &side);
        self.act(path, move |id, version| write_one(id, version, write));
    }

    /// Run the gate on the draft.
    pub(super) fn validate(self) {
        if self.validating.get() {
            return;
        }
        self.validating.set(true);
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::validate(&id, At::Draft).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.validating.set(false);
            match result {
                Ok(v) => self.checked.set(Some(Checked {
                    at_ms: js_sys::Date::now(),
                    problems: v.problems,
                })),
                Err(e) => self.refused(&e),
            }
        });
    }

    /// Publish in the editor: its dialog names the revision and takes the
    /// message.
    pub(super) fn publish(self) {
        self.editor.publish_when_open();
        self.ctx.go(ThemeRoute::Edit(self.id()));
    }

    /// Open the draft in the editor.
    pub(super) fn edit(self) {
        self.ctx.go(ThemeRoute::Edit(self.id()));
    }

    /// Run `call` with the draft's current version, then read everything
    /// again.
    fn act<F, Fut>(self, path: String, call: F)
    where
        F: FnOnce(String, u64) -> Fut + 'static,
        Fut: std::future::Future<Output = Result<(), ThemeError>> + 'static,
    {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.notice.set(String::new());
        self.reopened.update(|r| r.retain(|p| *p != path));
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = async {
                let summary = self.ctx.fetch_summary(&id).await?;
                let version = summary.draft.as_ref().map_or(0, |d| d.version);
                call(id.clone(), version).await
            }
            .await;
            if !self.ctx.current(generation) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(()) => {
                    self.merging.set(None);
                    self.reload();
                }
                Err(e) => self.refused(&e),
            }
        });
    }

    fn refused(self, error: &ThemeError) {
        if let Some(message) = self.ctx.failed(error) {
            self.notice.set(message);
        }
    }
}

/// The write that puts `side` at `path` in the draft (an image or a font as
/// base64).
fn write_of(path: &str, side: &Side) -> FileWrite {
    match side {
        Side::Text(text) => FileWrite::text(path, text.clone()),
        Side::Absent => FileWrite::delete(path),
        Side::Binary { base64, .. } => FileWrite::base64(path, base64.clone()),
    }
}

async fn write_one(id: String, version: u64, write: FileWrite) -> Result<(), ThemeError> {
    let body = WriteFiles {
        draft_version: version,
        files: vec![write],
    };
    api::write_files(&id, &body).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_side_is_written_as_it_was_read() {
        assert_eq!(
            write_of("a.css", &Side::Text("b{}".into())),
            FileWrite::text("a.css", "b{}")
        );
        assert_eq!(write_of("a.css", &Side::Absent), FileWrite::delete("a.css"));
        let image = Side::Binary {
            size: 4,
            sha256: "s".into(),
            base64: "iVBORw==".into(),
        };
        assert_eq!(
            write_of("assets/img/a.png", &image),
            FileWrite::base64("assets/img/a.png", "iVBORw==")
        );
    }
}
