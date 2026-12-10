//! The Import screen (`View::Import`, Authors and up, under the Site group): bring a
//! WordPress site in from its export file.
//!
//! The file goes to the server as it is (`POST /admin/api/import/uploads`), which reads
//! it and says what it holds. A dry run comes first: it shows everything the import
//! would do and changes nothing. The import itself then runs as a job on the server;
//! the screen reads its progress about once a second and, when it ends, its report:
//! the tally per kind of object and the findings, a page at a time, by level. If the
//! user's role can't do all of it, the run stops before writing anything and says
//! what it needs; "Import the rest" runs it again, leaving those things out.
//!
//! A job runs on the server whatever the screen does: leaving and coming back finds
//! it again (`open` reads the user's jobs). Pure rules and words live in [`model`];
//! the markup in [`view`].

mod model;
mod view;

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::media_upload::open_file_picker;
use super::{AuthCtx, View, api};
use crate::api::{Finding, ImportJob, ImportUpload, SaveError, StartImport};

pub(super) use view::import_view;

/// How long the screen waits between two reads of a running job.
const POLL_MS: u32 = 1000;

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ImportScreen {
    /// The export on the server, once read.
    upload: Signal<Option<ImportUpload>>,
    /// The file being sent, by name, while it is.
    sending: Signal<Option<String>>,
    /// The last job started on this upload (running, or ended).
    job: Signal<Option<ImportJob>>,
    /// Whether a dry run of this upload, with the options as they are, has ended (the
    /// second stage is done).
    tried: Signal<bool>,
    /// A run has been asked for and the server hasn't answered yet.
    starting: Signal<bool>,
    overwrite: Signal<bool>,
    author_role: Signal<String>,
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
    view: Signal<View>,
    auth: AuthCtx,
}

impl ImportScreen {
    pub(super) fn new(view: Signal<View>, auth: AuthCtx) -> Self {
        ImportScreen {
            upload: Signal::new(None),
            sending: Signal::new(None),
            job: Signal::new(None),
            tried: Signal::new(false),
            starting: Signal::new(false),
            overwrite: Signal::new(false),
            author_role: Signal::new(model::DEFAULT_ROLE.to_owned()),
            level: Signal::new("warning".to_owned()),
            findings: Signal::new(Vec::new()),
            reading: Signal::new(false),
            error: Signal::new(None),
            generation: Signal::new(0),
            view,
            auth,
        }
    }

    /// Show the screen. A job of this user's still running on the server is picked
    /// up again; otherwise the screen keeps what it showed last.
    pub(super) fn open(self) {
        self.view.set(View::Import);
        if self.running() {
            return;
        }
        let generation = self.generation.get();
        spawn_local(async move {
            let jobs = api::list_import_jobs().await;
            if !self.job.is_alive() || self.generation.get() != generation || self.running() {
                return;
            }
            match jobs {
                Ok(jobs) => {
                    let mine = self
                        .auth
                        .me_user
                        .with(|me| me.as_ref().map(|u| u.username.clone()));
                    if let Some(job) = jobs
                        .into_iter()
                        .find(|j| j.status == "running" && Some(&j.started_by) == mine.as_ref())
                    {
                        self.start_over();
                        self.upload.set(Some(job.upload.clone()));
                        self.follow(job);
                    }
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                // The list only finds a job left running; the screen works without it.
                Err(api::ApiError::Message(_)) => {}
            }
        });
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

    /// Run the upload: a dry run, or the import; `skip_not_permitted` leaves out what
    /// the user's role may not do.
    fn run(self, dry_run: bool, skip_not_permitted: bool) {
        if self.running() {
            return;
        }
        let Some(upload_id) = self.upload.with(|u| u.as_ref().map(|u| u.id.clone())) else {
            return;
        };
        let body = StartImport {
            upload_id,
            dry_run,
            overwrite: self.overwrite.get(),
            author_role: self.author_role.get(),
            skip_not_permitted,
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
                Err(SaveError::Unauthorized) => self.auth.session_expired(),
                Err(SaveError::Rejected(r)) => self.error.set(Some(r.message)),
            }
        });
    }

    /// Show `job` and read it again every [`POLL_MS`] until it ends.
    fn follow(self, job: ImportJob) {
        let id = job.id.clone();
        let ended = job.status != "running";
        self.job.set(Some(job));
        if ended {
            self.ended();
            return;
        }
        let generation = self.generation.get();
        spawn_local(async move {
            loop {
                TimeoutFuture::new(POLL_MS).await;
                if !self.job.is_alive() || self.generation.get() != generation {
                    return;
                }
                // Findings come once it has ended, by tab (`ended`).
                match api::get_import_job(&id, 0, 0, "").await {
                    Ok(job) => {
                        if !self.job.is_alive() || self.generation.get() != generation {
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
    /// tab of the most serious level it has.
    fn ended(self) {
        let Some((dry_run, level)) = self.job.with(|j| {
            j.as_ref().map(|j| {
                let level = j.result.as_ref().map_or("warning", model::first_level);
                (j.dry_run, level.to_owned())
            })
        }) else {
            return;
        };
        let stopped = self.job.with(|j| {
            j.as_ref()
                .and_then(|j| j.result.as_ref())
                .is_some_and(|r| r.stopped)
        });
        if dry_run && !stopped {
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
