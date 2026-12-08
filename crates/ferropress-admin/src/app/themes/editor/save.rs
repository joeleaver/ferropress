//! The editor's writes: saving typed text to the draft once typing stops,
//! validating, publishing, discarding the draft, adding, deleting and restoring
//! files, and bringing a draft that fell behind live up to date.
//!
//! Every write names the draft version it was made against; a 409 means someone
//! else (another tab, an agent over MCP) saved first. Saving then stops and the
//! stale banner offers to reload the draft, keeping what was typed in its tab.

use wasm_bindgen_futures::spawn_local;

use super::super::route::ThemeRoute;
use super::{Dialog, EditorState, model};
use crate::api::themes::{
    self as api, At, FileEntry, FileWrite, Issue, PublishDraft, RebaseDraft, ThemeError, WriteFiles,
};

/// How long typing must stop before the draft is saved.
const SAVE_AFTER_MS: u32 = 800;

/// The time now (epoch ms).
fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// The problems a refused request carries (a gate failure's), if any.
fn problems_of(error: &ThemeError) -> Vec<Issue> {
    error.problems.clone()
}

/// What a refused write says: its problems when it names any (a file over the
/// limits, of a type a theme can't hold, or not what its name says), since the
/// message alone is only their heading.
fn refusal_text(message: String, problems: &[Issue]) -> String {
    if problems.is_empty() {
        message
    } else {
        problems
            .iter()
            .map(|p| p.message.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl EditorState {
    /// Save once typing has stopped for a moment.
    pub(super) fn schedule_save(self) {
        self.edit_seq.update(|n| *n += 1);
        let seq = self.edit_seq.get();
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(SAVE_AFTER_MS).await;
            if self.edit_seq.is_alive() && self.edit_seq.get() == seq {
                self.save().await;
            }
        });
    }

    /// Save every unsaved tab now, waiting for a save already in flight. True
    /// when nothing typed is left unsaved.
    pub(super) async fn flush(self) -> bool {
        while self.saving.is_alive() && self.saving.get() {
            gloo_timers::future::TimeoutFuture::new(50).await;
        }
        if !self.saving.is_alive() {
            return false;
        }
        self.save().await;
        !self.tabs.with(|t| t.any_dirty())
    }

    /// Send the unsaved tabs to the draft (the first save starts it).
    async fn save(self) {
        if self.stale.get() || self.read_only() {
            return;
        }
        if self.saving.get() {
            self.save_again.set(true);
            return;
        }
        let Some(body) = self.tabs.with(|t| t.save_body(self.draft_version.get())) else {
            return;
        };
        self.saving.set(true);
        let id = self.id();
        let opening = self.opening();
        let result = api::write_files(&id, &body).await;
        if !self.still_open(opening) {
            return;
        }
        self.saving.set(false);
        match result {
            Ok(written) => {
                let started = body.draft_version == 0;
                self.took_write(written.draft_version);
                self.set_tabs(|t| t.mark_saved(&body));
                self.saved_at.set(Some(now_ms()));
                // A change makes the last validation say nothing about the draft:
                // the quick check's findings show until Validate runs again.
                let mut problems = written.quick_check.errors;
                problems.extend(written.quick_check.warnings);
                self.problems.set(problems);
                self.validated_at.set(None);
                self.validated_ok.set(None);
                self.reload_listing(started);
                if self.save_again.get() {
                    self.save_again.set(false);
                    Box::pin(self.save()).await;
                }
            }
            Err(e) if e.is_conflict() => {
                self.save_again.set(false);
                self.stale.set(true);
            }
            Err(e) => {
                self.save_again.set(false);
                if let Some(message) = self.ctx.failed(&e) {
                    self.action_error.set(message);
                }
            }
        }
    }

    /// Re-read the theme's summary and file list (not the open tabs) after a
    /// write changed which files the draft holds. `started`: the write started
    /// the draft, so the tree now lists the draft's files.
    pub(super) fn reload_listing(self, started: bool) {
        self.reload_listing_then(started, |_, _| {});
    }

    /// [`Self::reload_listing`], then `listed` with the file list just read, when it was
    /// read and the editor still shows this theme. After a write that list is the draft's:
    /// a landed write always leaves a draft, and `take_summary` has just recorded it, so
    /// [`Self::at`] answers [`At::Draft`].
    pub(super) fn reload_listing_then(
        self,
        started: bool,
        listed: impl FnOnce(EditorState, &[FileEntry]) + 'static,
    ) {
        let id = self.id();
        let generation = self.ctx.now();
        let written = self.written.get();
        spawn_local(async move {
            let Ok(summary) = self.ctx.fetch_summary(&id).await else {
                return;
            };
            if !self.ctx.current(generation) {
                return;
            }
            if started || summary.draft.is_some() {
                self.take_summary(&summary, written);
            }
            if let Ok(files) = api::list_files(&id, self.at()).await
                && self.ctx.current(generation)
            {
                listed(self, &files);
                self.files.set(files);
            }
        });
    }

    /// Run the gate on what the editor shows (the draft, else live).
    pub(super) fn validate(self) {
        if self.validating.get() {
            return;
        }
        self.validating.set(true);
        self.action_error.set(String::new());
        let id = self.id();
        let opening = self.opening();
        spawn_local(async move {
            let flushed = self.flush().await;
            if !self.still_open(opening) {
                return;
            }
            if !flushed {
                self.validating.set(false);
                return;
            }
            let version = self.draft_version.get();
            let result = api::validate(&id, self.at()).await;
            if !self.still_open(opening) {
                return;
            }
            self.validating.set(false);
            match result {
                Ok(validation) => {
                    self.problems.set(validation.problems);
                    self.validated_at.set(Some(now_ms()));
                    self.validated_ok.set(validation.ok.then_some(version));
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error.set(message);
                    }
                }
            }
        });
    }

    /// Open the publish dialog: save first, then list what the draft changes
    /// against live.
    pub(super) fn open_publish(self) {
        self.action_error.set(String::new());
        self.publish_diff.set(Vec::new());
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            if !self.flush().await || !self.ctx.current(generation) {
                return;
            }
            self.open_dialog(Dialog::Publish);
            match api::diff(&id, At::Live, At::Draft).await {
                Ok(diff) if self.ctx.current(generation) => self.publish_diff.set(diff.files),
                Ok(_) => {}
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error.set(message);
                    }
                }
            }
        });
    }

    /// Publish the draft as the next revision. The server runs the gate again;
    /// a refusal shows its problems in the list.
    pub(super) fn publish(self) {
        if self.busy.get() {
            return;
        }
        let message = self.publish_message.get().trim().to_owned();
        if message.is_empty() {
            self.action_error
                .set("Say in a few words what changed.".to_owned());
            return;
        }
        self.busy.set(true);
        self.action_error.set(String::new());
        let id = self.id();
        let body = PublishDraft {
            draft_version: self.draft_version.get(),
            message,
        };
        let opening = self.opening();
        spawn_local(async move {
            let result = api::publish(&id, &body).await;
            if !self.still_open(opening) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(published) => {
                    self.dialog.set(Dialog::None);
                    self.publish_message.set(String::new());
                    self.published.set(Some(published.rev.number));
                    self.problems.set(published.warnings);
                    self.validated_ok.set(None);
                    self.took_write(0);
                    self.refresh(true);
                }
                Err(e) => {
                    if e.is_conflict() {
                        self.after_publish_conflict(id.clone(), opening);
                    }
                    let problems = problems_of(&e);
                    if !problems.is_empty() {
                        self.problems.set(problems);
                        self.validated_at.set(Some(now_ms()));
                        self.validated_ok.set(None);
                    }
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error.set(message);
                    }
                }
            }
        });
    }

    /// A publish answered 409. Only a draft that moved since this editor last
    /// wrote it (its version is no longer the editor's) is stale; a 409 for
    /// live or the files moving under the draft leaves it as it was, and the
    /// server's message says to bring it up to date. Reading the summary also
    /// shows the waiting deploy's banner. The editor's draft version is left
    /// alone: taking the newer one here would let the next save overwrite the
    /// other writer's change. A write of ours answered meanwhile makes the
    /// summary's version say nothing about other writers, so it is ignored.
    fn after_publish_conflict(self, id: String, opening: u64) {
        let written = self.written.get();
        spawn_local(async move {
            let Ok(summary) = self.ctx.fetch_summary(&id).await else {
                return;
            };
            if self.still_open(opening)
                && self.written.get() == written
                && model::draft_moved(&summary, self.draft_version.get())
            {
                self.stale.set(true);
            }
        });
    }

    /// Throw the draft away; the editor shows live again.
    pub(super) fn discard(self) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.action_error.set(String::new());
        let id = self.id();
        let version = self.draft_version.get();
        let opening = self.opening();
        spawn_local(async move {
            let result = api::discard_draft(&id, version).await;
            if !self.still_open(opening) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(()) => {
                    self.dialog.set(Dialog::None);
                    self.took_write(0);
                    self.problems.set(Vec::new());
                    self.validated_at.set(None);
                    self.validated_ok.set(None);
                    self.saved_at.set(None);
                    self.refresh(true);
                }
                Err(e) if e.is_conflict() => self.stale.set(true),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error.set(message);
                    }
                }
            }
        });
    }

    /// Write `files` to the draft outside the typing path (add, delete,
    /// restore), then re-read the tree. `then` runs once it landed.
    pub(super) fn write_now(self, files: Vec<FileWrite>, then: impl FnOnce(EditorState) + 'static) {
        self.write_now_listed(files, then, |_, _| {});
    }

    /// [`Self::write_now`], then `listed` with the draft's file list the write re-read, once
    /// it is read ([`Self::reload_listing_then`]).
    pub(super) fn write_now_listed(
        self,
        files: Vec<FileWrite>,
        then: impl FnOnce(EditorState) + 'static,
        listed: impl FnOnce(EditorState, &[FileEntry]) + 'static,
    ) {
        if self.busy.get() || self.read_only() {
            return;
        }
        self.busy.set(true);
        self.action_error.set(String::new());
        let id = self.id();
        let opening = self.opening();
        spawn_local(async move {
            let flushed = self.flush().await;
            if !self.still_open(opening) {
                return;
            }
            if !flushed {
                self.busy.set(false);
                return;
            }
            let body = WriteFiles {
                draft_version: self.draft_version.get(),
                files,
            };
            let result = api::write_files(&id, &body).await;
            if !self.still_open(opening) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(written) => {
                    let started = body.draft_version == 0;
                    self.took_write(written.draft_version);
                    self.saved_at.set(Some(now_ms()));
                    let mut problems = written.quick_check.errors;
                    problems.extend(written.quick_check.warnings);
                    self.problems.set(problems);
                    self.validated_at.set(None);
                    self.validated_ok.set(None);
                    self.reload_listing_then(started, listed);
                    then(self);
                }
                Err(e) if e.is_conflict() => self.stale.set(true),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error
                            .set(refusal_text(message, &problems_of(&e)));
                    }
                }
            }
        });
    }

    /// Add the file the new-file dialog names, empty, and open it.
    pub(super) fn create_file(self) {
        let existing = self.files.get();
        match model::check_new_path(&self.new_path.get(), &existing) {
            Err(why) => self.action_error.set(why.to_owned()),
            Ok(path) => {
                let open = path.clone();
                self.write_now(vec![FileWrite::text(path, String::new())], move |state| {
                    state.dialog.set(Dialog::None);
                    state.new_path.set(String::new());
                    state.open_file(open, None);
                });
            }
        }
    }

    /// Delete the file picked in the tree from the draft (live keeps serving it
    /// until the draft is published).
    pub(super) fn delete_selected(self) {
        let Some(path) = self.selected.get() else {
            return;
        };
        if !super::super::super::confirm(&format!(
            "Delete {path} from the draft? The site keeps serving it until you publish, and you can restore it until then."
        )) {
            return;
        }
        let closing = path.clone();
        self.write_now(vec![FileWrite::delete(path)], move |state| {
            state.drop_tab(&closing);
            state.selected.set(None);
        });
    }

    /// Put live's version of `path`, deleted in the draft, back into it.
    pub(super) fn restore(self, path: String) {
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::read_file(&id, &path, At::Live).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(file) => {
                    self.write_now(vec![file.write_back(path)], |_| {});
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error.set(message);
                    }
                }
            }
        });
    }

    /// Bring the draft up to date with live (it started from an older
    /// revision). Conflicting files go to the conflicts screen.
    pub(super) fn update_draft(self) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.action_error.set(String::new());
        let id = self.id();
        let opening = self.opening();
        let generation = self.ctx.now();
        spawn_local(async move {
            let flushed = self.flush().await;
            if !self.still_open(opening) {
                return;
            }
            if !flushed {
                self.busy.set(false);
                return;
            }
            let result = api::rebase(
                &id,
                &RebaseDraft {
                    onto_disk_base: None,
                    onto_live: true,
                },
            )
            .await;
            if !self.still_open(opening) {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(rebased) if rebased.conflicts.is_empty() => {
                    self.took_write(rebased.draft_version);
                    self.validated_ok.set(None);
                    self.refresh(false);
                }
                // The conflicts are the user's to resolve, if they're still here.
                Ok(_) if self.ctx.current(generation) => {
                    self.ctx.go(ThemeRoute::Conflicts(id));
                }
                Ok(_) => {}
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.action_error.set(message);
                    }
                }
            }
        });
    }

    /// After a 409: read the draft again. What was typed stays in its tab,
    /// compared against the draft's text, and saves again on the next edit.
    pub(super) fn reload_draft(self) {
        self.stale.set(false);
        self.action_error.set(String::new());
        self.refresh(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_write_says_its_problems_when_it_names_any() {
        let issue = |message: &str| Issue {
            message: message.to_owned(),
            ..Issue::default()
        };
        assert_eq!(
            refusal_text("The server answered 400: refused".into(), &[]),
            "The server answered 400: refused"
        );
        assert_eq!(
            refusal_text(
                "The server answered 400: the theme would exceed its size limits".into(),
                &[
                    issue("a.png is 17 MB; at most 16 MB."),
                    issue("b.bmp: not a type.")
                ]
            ),
            "a.png is 17 MB; at most 16 MB. b.bmp: not a type."
        );
    }
}
