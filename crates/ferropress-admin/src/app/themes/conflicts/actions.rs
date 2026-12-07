//! What the conflicts screen does: bring the new files into the draft, give a
//! conflict a side (or change it), check an older version, validate, and hand
//! the publish to the editor.

use wasm_bindgen_futures::spawn_local;

use super::super::route::ThemeRoute;
use super::model::Side;
use super::{Checked, Choice, ConflictsState, OlderChoice};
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

    /// Give an open conflict a side.
    pub(super) fn resolve(self, path: String, keep: Keep) {
        let choice = match keep {
            Keep::Ours => Choice::Ours,
            Keep::Theirs => Choice::Theirs,
        };
        self.remember(path.clone(), choice);
        self.act(path.clone(), move |id, version| async move {
            let body = ResolveConflicts {
                draft_version: version,
                resolutions: vec![Resolution { path, keep }],
            };
            api::resolve_conflicts(&id, &body).await.map(|_| ())
        });
    }

    /// Change the side of a resolved conflict: the server has no conflict to
    /// resolve any more, so the chosen side's version is written.
    pub(super) fn change(self, path: String, choice: Choice) {
        let Some((ours, theirs)) = self.conflicts.with(|c| {
            c.iter()
                .find(|c| c.path == path)
                .map(|c| (c.ours.clone(), c.theirs.clone()))
        }) else {
            return;
        };
        let side = if choice == Choice::Theirs {
            theirs
        } else {
            ours
        };
        let write = write_of(&path, &side);
        self.remember(path.clone(), choice);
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

    /// Remember the side chosen for `path` on this visit (the routes keep
    /// only that it was resolved).
    fn remember(self, path: String, choice: Choice) {
        self.chosen.update(|c| {
            c.retain(|(p, _)| *p != path);
            c.push((path, choice));
        });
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
                Ok(()) => self.reload(),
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
