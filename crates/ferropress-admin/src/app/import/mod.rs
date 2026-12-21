//! The Import screen (`View::Import`, Administrators only, under the Site group): bring
//! a WordPress site in from its export file. Anyone else who reaches it is told only
//! Administrators can import, and the screen does nothing for them (the server refuses
//! them too).
//!
//! The file goes to the server as it is (`POST /admin/api/import/uploads`), which reads
//! it and says what it holds. A dry run comes first: it shows everything the import
//! would do and changes nothing. The import itself then runs as a job on the server;
//! the screen reads its progress about once a second and, when it ends, its report:
//! the tally per kind of object and the findings, a page at a time, by level.
//!
//! A site that no longer serves its files is imported with an archive of its uploads
//! folder beside the export ([`archive`]).
//!
//! A job runs on the server whatever the screen does: leaving and coming back finds
//! it again (`open` reads the user's jobs). The screen reads a running job only while
//! it shows: each visit's reads stop when the user leaves, and the next visit starts
//! its own. One import runs at a time on a site, so
//! while someone else's runs the screen shows it (whose, of what, how far) in place of
//! the run buttons, with Cancel; any Administrator may cancel any running job, which
//! then ends `cancelled` with the report of what it did. Pure rules and words live in
//! [`model`]; the markup in [`view`].

mod archive;
mod model;
mod view;

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::media_upload::open_file_picker;
use super::{AuthCtx, View, api};
use crate::api::{Finding, ImportJob, ImportUpload, SaveError, StartError, StartImport};
use archive::ArchiveSlot;

pub(super) use view::import_view;

#[cfg(test)]
#[path = "screen_tests.rs"]
mod screen_tests;

/// How long the screen waits between two reads of a running job.
const POLL_MS: u32 = 1000;

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ImportScreen {
    /// The export on the server, once read.
    upload: Signal<Option<ImportUpload>>,
    /// The archive of the old site's uploads folder, if one was added.
    archive: ArchiveSlot,
    /// The file being sent, by name, while it is.
    sending: Signal<Option<String>>,
    /// The last job started on this upload (running, or ended).
    job: Signal<Option<ImportJob>>,
    /// Whether a dry run of this upload, with the options as they are, has ended (the
    /// second stage is done).
    tried: Signal<bool>,
    /// A run has been asked for and the server hasn't answered yet.
    starting: Signal<bool>,
    /// Someone else's job running on the site, which keeps this user's from starting.
    busy: Signal<Option<ImportJob>>,
    /// A cancel has been asked for and the server hasn't answered yet.
    cancelling: Signal<bool>,
    overwrite: Signal<bool>,
    /// Convert every unchanged post and page again.
    reconvert: Signal<bool>,
    /// Download the images posts show from other sites into the media library.
    fetch_external: Signal<bool>,
    author_role: Signal<String>,
    /// The page that listed the posts on the old site, by its path there; blank for none.
    posts_page: Signal<String>,
    /// The findings tab showing (`error`, `warning`, `note`).
    level: Signal<String>,
    /// The findings read so far, of `level`.
    findings: Signal<Vec<Finding>>,
    /// A page of findings is being read.
    reading: Signal<bool>,
    /// The last thing that went wrong, in words.
    error: Signal<Option<String>>,
    /// Bumped whenever the screen starts over, so a read that lands after the user
    /// moved on touches nothing.
    generation: Signal<u64>,
    /// Bumped each time the screen is opened: a loop reading a running job belongs to
    /// one visit, and stops once the user has left it ([`Self::on_visit`]).
    visit: Signal<u64>,
    /// Bumped each time a loop starts following someone else's job, so only the
    /// latest one goes on.
    busy_poll: Signal<u64>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl ImportScreen {
    pub(super) fn new(view: Signal<View>, auth: AuthCtx) -> Self {
        ImportScreen {
            upload: Signal::new(None),
            archive: ArchiveSlot::new(auth),
            sending: Signal::new(None),
            job: Signal::new(None),
            tried: Signal::new(false),
            starting: Signal::new(false),
            busy: Signal::new(None),
            cancelling: Signal::new(false),
            overwrite: Signal::new(false),
            reconvert: Signal::new(false),
            fetch_external: Signal::new(false),
            author_role: Signal::new(model::DEFAULT_ROLE.to_owned()),
            posts_page: Signal::new(String::new()),
            level: Signal::new("warning".to_owned()),
            findings: Signal::new(Vec::new()),
            reading: Signal::new(false),
            error: Signal::new(None),
            generation: Signal::new(0),
            visit: Signal::new(0),
            busy_poll: Signal::new(0),
            view,
            auth,
        }
    }

    /// Show the screen. A job of this user's still running on the server is picked
    /// up again, and someone else's is shown as keeping theirs from starting;
    /// otherwise the screen keeps what it showed last.
    pub(super) fn open(self) {
        self.view.set(View::Import);
        let visit = self.begin_visit();
        if !self.may_import() || self.starting.get() {
            // A start still unanswered follows its job when the answer comes.
            return;
        }
        if let Some(job) = self
            .job
            .with(|j| j.as_ref().filter(|j| j.status == "running").cloned())
        {
            // The last visit's reads stopped when the user left: read it again.
            self.follow(job);
            return;
        }
        let generation = self.generation.get();
        spawn_local(async move {
            let jobs = api::list_import_jobs().await;
            if !self.job.is_alive()
                || !self.on_visit(visit)
                || self.generation.get() != generation
                || self.running()
            {
                return;
            }
            match jobs {
                Ok(jobs) => {
                    let me = self.me();
                    let Some(job) = jobs.into_iter().find(|j| j.status == "running") else {
                        // Someone else's shown on an earlier visit has ended since.
                        self.busy.set(None);
                        return;
                    };
                    if model::is_mine(&job, me.as_deref()) {
                        self.start_over();
                        self.upload.set(Some(job.upload.clone()));
                        self.archive.show(job.uploads_archive.clone());
                        self.follow(job);
                    } else {
                        self.watch_busy(job);
                    }
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                // The list only finds a job left running; the screen works without it.
                Err(api::ApiError::Message(_)) => {}
            }
        });
    }

    /// Start a new visit to the screen; returns it.
    fn begin_visit(self) -> u64 {
        self.visit.update(|v| *v += 1);
        self.visit.get()
    }

    /// Whether visit `visit` is still the one showing: the user hasn't left the
    /// screen, nor opened it again since.
    fn on_visit(self, visit: u64) -> bool {
        self.visit.is_alive() && self.view.get() == View::Import && self.visit.get() == visit
    }

    /// Whether the loop [`Self::follow`] started in `generation` on `visit` goes on:
    /// the screen still shows that job, on that visit.
    fn following(self, generation: u64, visit: u64) -> bool {
        self.job.is_alive() && self.generation.get() == generation && self.on_visit(visit)
    }

    /// Whether the loop [`Self::watch_busy`] started as `poll` on `visit`, reading
    /// job `id`, goes on: it is the newest such loop, on that visit, and the job is
    /// still the one shown.
    fn watching_busy(self, poll: u64, visit: u64, id: &str) -> bool {
        self.busy.is_alive()
            && self.busy_poll.get() == poll
            && self.on_visit(visit)
            && self.busy.with(|b| b.as_ref().is_some_and(|b| b.id == id))
    }

    /// Whether the signed-in user may import: an Administrator.
    fn may_import(self) -> bool {
        self.auth.me_user.with(super::is_admin)
    }

    /// The signed-in user's login name.
    fn me(self) -> Option<String> {
        self.auth
            .me_user
            .with(|me| me.as_ref().map(|u| u.username.clone()))
    }

    /// Whether another user's job is running on the site, keeping this user's back.
    fn blocked(self) -> bool {
        self.busy.with(Option::is_some)
    }

    /// Whether a job is running, or one has been asked for and not yet answered.
    fn running(self) -> bool {
        self.starting.get()
            || self
                .job
                .with(|j| j.as_ref().is_some_and(|j| j.status == "running"))
    }

    /// Change an option. A dry run done with the old options no longer vouches for
    /// the import, so it is to be run again.
    fn set_option(self, apply: impl FnOnce(Self)) {
        if !self.running() {
            apply(self);
            self.tried.set(false);
        }
    }

    /// Forget the upload, the job and its report.
    fn start_over(self) {
        self.generation.update(|g| *g += 1);
        // An unanswered start belongs to the generation just left behind.
        self.starting.set(false);
        self.upload.set(None);
        self.sending.set(None);
        self.job.set(None);
        self.tried.set(false);
        self.findings.set(Vec::new());
        self.reading.set(false);
        self.error.set(None);
    }

    /// Open the file picker; the chosen export is sent at once. Call from a click.
    fn choose(self) {
        if self.running() || self.sending.with(Option::is_some) {
            return;
        }
        open_file_picker(".xml,application/xml,text/xml", false, move |files| {
            if let Some(file) = files.into_iter().next() {
                self.send(file);
            }
        });
    }

    fn send(self, file: web_sys::File) {
        // The uploads archive stays: a corrected export of the same site needs it again.
        self.start_over();
        self.sending.set(Some(file.name()));
        let generation = self.generation.get();
        spawn_local(async move {
            let result = api::upload_export(&file).await;
            if !self.sending.is_alive() || self.generation.get() != generation {
                return;
            }
            self.sending.set(None);
            match result {
                Ok(upload) => self.upload.set(Some(upload)),
                Err(SaveError::Unauthorized) => self.auth.session_expired(),
                Err(SaveError::Rejected(r)) => self.error.set(Some(r.message)),
            }
        });
    }

    /// Run the upload: a dry run, or the import.
    fn run(self, dry_run: bool) {
        if self.running() || self.blocked() || self.archive.sending() {
            return;
        }
        let Some(upload_id) = self.upload.with(|u| u.as_ref().map(|u| u.id.clone())) else {
            return;
        };
        let body = StartImport {
            upload_id,
            dry_run,
            overwrite: self.overwrite.get(),
            reconvert: self.reconvert.get(),
            fetch_external_images: self.fetch_external.get(),
            author_role: self.author_role.get(),
            posts_page: Some(self.posts_page.get().trim().to_owned()).filter(|p| !p.is_empty()),
            uploads_archive_id: self.archive.id(),
        };
        self.generation.update(|g| *g += 1);
        self.starting.set(true);
        // The last run's report and bar give way to this one's.
        self.job.set(None);
        self.error.set(None);
        self.findings.set(Vec::new());
        let generation = self.generation.get();
        spawn_local(async move {
            let started = api::start_import(&body).await;
            if !self.job.is_alive() || self.generation.get() != generation {
                return;
            }
            self.starting.set(false);
            match started {
                Ok(job) => self.follow(job),
                // Someone else's import is running: show it, with what to do.
                Err(StartError::Busy { running, .. }) => self.watch_busy(*running),
                Err(StartError::Refused(SaveError::Unauthorized)) => self.auth.session_expired(),
                Err(StartError::Refused(SaveError::Rejected(r))) => {
                    if r.field.as_deref() == Some("uploads_archive_id") {
                        // Dropped after an hour unused, say: it is to be added again.
                        self.archive.lost(r.message);
                        self.tried.set(false);
                    } else {
                        self.error.set(Some(r.message));
                    }
                }
            }
        });
    }

    /// Show someone else's running `job`, and read it again every [`POLL_MS`] until it
    /// ends (then this user may run theirs) or the user leaves the screen. A loop
    /// started earlier for it gives way to this one.
    fn watch_busy(self, job: ImportJob) {
        if job.status != "running" {
            self.busy.set(None);
            return;
        }
        let id = job.id.clone();
        self.busy.set(Some(job));
        self.busy_poll.update(|p| *p += 1);
        let poll = self.busy_poll.get();
        let visit = self.visit.get();
        let shown = id.clone();
        let current = move || self.watching_busy(poll, visit, &shown);
        spawn_local(async move {
            loop {
                TimeoutFuture::new(POLL_MS).await;
                if !current() {
                    return;
                }
                match api::get_import_job(&id, 0, 0, "").await {
                    Ok(job) => {
                        if !current() {
                            return;
                        }
                        let ended = job.status != "running";
                        self.busy.set((!ended).then_some(job));
                        if ended {
                            return;
                        }
                    }
                    Err(api::ApiError::Unauthorized) => return self.auth.session_expired(),
                    // Gone (a restart forgets jobs) or unreadable: let this user try; a
                    // start refused as busy shows the running job again.
                    Err(api::ApiError::Message(_)) => {
                        self.busy.set(None);
                        return;
                    }
                }
            }
        });
    }

    /// Cancel the running job shown: this user's own, or the one keeping theirs back.
    /// It stops after the object it is on; the screen follows it until it has.
    fn cancel(self) {
        let Some(id) = self
            .busy
            .with(|b| b.as_ref().map(|b| b.id.clone()))
            .or_else(|| {
                self.job.with(|j| {
                    j.as_ref()
                        .filter(|j| j.status == "running")
                        .map(|j| j.id.clone())
                })
            })
        else {
            return;
        };
        if self.cancelling.get() {
            return;
        }
        self.cancelling.set(true);
        self.error.set(None);
        spawn_local(async move {
            let answer = api::cancel_import(&id).await;
            if !self.cancelling.is_alive() {
                return;
            }
            self.cancelling.set(false);
            match answer {
                Ok(job) => {
                    // Show who cancelled it at once; the loop following it sees it end.
                    if self
                        .busy
                        .with(|b| b.as_ref().is_some_and(|b| b.id == job.id))
                    {
                        self.busy.set(Some(job));
                    } else if self
                        .job
                        .with(|j| j.as_ref().is_some_and(|j| j.id == job.id))
                    {
                        self.job.set(Some(job));
                    }
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                // It ended meanwhile, most likely: the next read shows how.
                Err(api::ApiError::Message(m)) => self.error.set(Some(m)),
            }
        });
    }

    /// Show `job` and read it again every [`POLL_MS`] until it ends or the user
    /// leaves the screen (`open` follows it again on the next visit).
    fn follow(self, job: ImportJob) {
        let id = job.id.clone();
        let ended = job.status != "running";
        self.job.set(Some(job));
        if ended {
            self.ended();
            return;
        }
        let generation = self.generation.get();
        let visit = self.visit.get();
        let current = move || self.following(generation, visit);
        spawn_local(async move {
            loop {
                TimeoutFuture::new(POLL_MS).await;
                if !current() {
                    return;
                }
                // Findings come once it has ended, by tab (`ended`).
                match api::get_import_job(&id, 0, 0, "").await {
                    Ok(job) => {
                        if !current() {
                            return;
                        }
                        let running = job.status == "running";
                        self.job.set(Some(job));
                        if !running {
                            self.ended();
                            return;
                        }
                    }
                    Err(api::ApiError::Unauthorized) => return self.auth.session_expired(),
                    // A missed read: the next one tries again.
                    Err(api::ApiError::Message(_)) => {}
                }
            }
        });
    }

    /// The job ended: mark the stage, and read the first page of its findings on the
    /// tab of the most serious level it has. Only a dry run that finished vouches for
    /// the import: a cancelled one saw only part of the export.
    fn ended(self) {
        if self
            .job
            .with(|j| j.as_ref().is_some_and(|j| !j.dry_run && j.status == "done"))
        {
            // The server drops an archive once an import with it has finished.
            self.archive.show(None);
        }
        let Some((vouches, level)) = self.job.with(|j| {
            j.as_ref().map(|j| {
                let level = j.result.as_ref().map_or("warning", model::first_level);
                (j.dry_run && j.status == "done", level.to_owned())
            })
        }) else {
            return;
        };
        if vouches {
            self.tried.set(true);
        }
        self.show_level(level);
    }

    /// Show the findings of `level`, from the first.
    fn show_level(self, level: String) {
        // A read still on its way is for the old tab: this one owns `reading` now.
        self.reading.set(false);
        self.level.set(level);
        self.findings.set(Vec::new());
        self.read_findings();
    }

    /// Read the next page of the findings of the tab showing.
    fn read_findings(self) {
        let Some(id) = self.job.with(|j| j.as_ref().map(|j| j.id.clone())) else {
            return;
        };
        if self.reading.get() {
            return;
        }
        self.reading.set(true);
        let level = self.level.get();
        let offset = self.findings.with(Vec::len);
        let generation = self.generation.get();
        spawn_local(async move {
            let page = api::get_import_job(&id, offset, model::PAGE, &level).await;
            if !self.job.is_alive()
                || self.generation.get() != generation
                || self.level.get() != level
                || self.findings.with(Vec::len) != offset
            {
                return;
            }
            self.reading.set(false);
            match page {
                Ok(job) => {
                    let found = job
                        .result
                        .as_ref()
                        .map(|r| r.findings.clone())
                        .unwrap_or_default();
                    self.findings.update(|f| f.extend(found));
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => self.error.set(Some(e)),
            }
        });
    }
}
