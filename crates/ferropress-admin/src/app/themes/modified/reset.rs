//! Reset puts the files' version of paths into the draft (starting one if
//! there is none); nothing changes on the site until the draft is published.
//! Before resetting, each path's draft content is read, so the reset can be
//! undone by writing it back.

use wasm_bindgen_futures::spawn_local;

use super::super::route::ThemeRoute;
use super::{Done, ModifiedState};
use crate::api::themes::{self as api, At, FileWrite, ResetFiles, ThemeError, WriteFiles};

impl ModifiedState {
    /// Reset `path` (or, with `None`, every path that differs) to the files.
    pub(super) fn reset(self, path: Option<String>) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.notice.set(String::new());
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = reset_paths(self, &id, path).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(done) => {
                    self.done.set(Some(done));
                    // Live is unchanged, so its list stays (the reset rows say
                    // so); the draft's list has changed.
                    if self.against.get() == At::Draft {
                        self.reload();
                    } else {
                        // The summary now has a draft.
                        let _ = self.ctx.fetch_summary(&id).await;
                    }
                }
                Err(e) => self.refused(&e),
            }
        });
    }

    /// Put the draft back as it was before the last reset.
    pub(super) fn undo(self) {
        let Some(Done {
            undo: Some(files),
            draft_version,
            ..
        }) = self.done.get()
        else {
            return;
        };
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let body = WriteFiles {
                draft_version,
                files,
            };
            let result = api::write_files(&id, &body).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(_) => {
                    self.done.set(None);
                    if self.against.get() == At::Draft {
                        self.reload();
                    }
                }
                Err(e) if e.is_conflict() => self.notice.set(
                    "The draft changed since the reset, so it can\u{2019}t be undone here. Open the draft to put the files back by hand."
                        .to_owned(),
                ),
                Err(e) => self.refused(&e),
            }
        });
    }

    /// Open the draft in the editor.
    pub(super) fn open_draft(self) {
        self.ctx.go(ThemeRoute::Edit(self.id()));
    }

    fn refused(self, error: &ThemeError) {
        if let Some(message) = self.ctx.failed(error) {
            self.notice.set(message);
        }
    }
}

/// Read what the draft has at each path, then reset them.
async fn reset_paths(
    state: ModifiedState,
    id: &str,
    path: Option<String>,
) -> Result<Done, ThemeError> {
    let summary = state.ctx.fetch_summary(id).await?;
    let has_draft = summary.draft.is_some();
    let draft_version = summary.draft.as_ref().map_or(0, |d| d.version);
    // "Reset all" names the paths itself, so the undo covers exactly them:
    // everything the draft (or live, with no draft) has that the files don't.
    let paths = match path {
        Some(path) => vec![path],
        None => {
            let from = if has_draft { At::Draft } else { At::Live };
            api::diff(id, At::Base, from)
                .await?
                .files
                .into_iter()
                .map(|f| f.path)
                .collect()
        }
    };
    let from = if has_draft { At::Draft } else { At::Live };
    let mut undo = Some(Vec::with_capacity(paths.len()));
    for path in &paths {
        let before = match api::read_file(id, path, from).await {
            Ok(file) if file.is_text() => Some(FileWrite::text(path.clone(), file.content)),
            Ok(_) => None,
            Err(e) if e.status == Some(404) => Some(FileWrite::delete(path.clone())),
            Err(e) => return Err(e),
        };
        undo = undo.zip(before).map(|(mut all, one)| {
            all.push(one);
            all
        });
    }
    let reset = api::reset_files(
        id,
        &ResetFiles {
            draft_version,
            paths: Some(paths.clone()),
        },
    )
    .await?;
    Ok(Done {
        paths,
        undo,
        draft_version: reset.draft_version,
    })
}
