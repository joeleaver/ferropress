//! Imports started from the admin or over MCP: an export is uploaded once, then run
//! (a dry run, the import, a re-run) as **jobs** in the background, which their
//! starter watches until they finish. The admin's Import screen and MCP's
//! `import_wordpress` / `get_import_job` tools both go through here.
//!
//! * An upload is parsed when it arrives, so a file that is not a WordPress export is
//!   refused at once, and held in memory for its owner (one each: a new upload
//!   replaces theirs) for [`UPLOAD_TTL`] after it was last used.
//! * One import runs at a time on the site: two at once would plan against the same
//!   records and both write. Another start meanwhile is a conflict.
//! * A job is visible to whoever started it, and to Administrators. A finished one is
//!   kept for [`FINISHED_TTL`] (at most [`MAX_FINISHED`] of them).
//! * All of it is in memory: a restart forgets uploads and finished jobs, and stops a
//!   running one partway, as stopping the CLI would. Running it again finishes it
//!   (re-runs are idempotent: docs/import.md).

mod view;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ferropress_core::role::{Capability, Role};
use ferropress_import::wxr::{self, Export};
use tokio::sync::watch;

use super::progress::Progress;
use super::{MediaSource, Options, Outcome, WebFetch, apply, describe};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

pub use view::{ExportCounts, FindingsQuery, JobView, ResultView, UploadInfo};

/// The largest export the admin and MCP take. A larger one is imported with the CLI
/// (`ferropress-server import wordpress`), which reads it from disk.
pub const MAX_EXPORT_BYTES: usize = 64 << 20;
/// The most the uploads held for all users may take together.
const MAX_HELD_BYTES: usize = 4 * MAX_EXPORT_BYTES;
/// How long an upload is held after it was last used.
pub const UPLOAD_TTL: Duration = Duration::from_secs(60 * 60);
/// How long a finished job is kept.
pub const FINISHED_TTL: Duration = Duration::from_secs(60 * 60);
/// The most finished jobs kept; the oldest go first.
pub const MAX_FINISHED: usize = 20;

/// The site's uploads and import jobs. Cheap to clone: clones share them.
#[derive(Clone, Default)]
pub struct ImportJobs {
    inner: Arc<Mutex<Inner>>,
    source: JobSource,
}

#[derive(Default)]
struct Inner {
    uploads: HashMap<String, Upload>,
    jobs: HashMap<String, Job>,
}

struct Upload {
    owner: u64,
    info: UploadInfo,
    export: Arc<Export>,
    used: Instant,
}

struct Job {
    owner: u64,
    info: view::JobInfo,
    progress: Arc<Progress>,
    state: JobState,
    done: watch::Receiver<bool>,
    finished: Option<Instant>,
}

enum JobState {
    Running,
    Done(Arc<Outcome>),
    Failed(String),
}

/// Where a job's media comes from: the web, public addresses only.
#[derive(Clone, Default)]
enum JobSource {
    #[default]
    Web,
    /// Tests: these bytes for every file, fetching nothing.
    #[cfg(test)]
    Fixed(Vec<u8>),
}

impl MediaSource for JobSource {
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        match self {
            JobSource::Web => {
                let web = WebFetch {
                    policy: super::HostPolicy::PublicOnly,
                };
                web.fetch(file, url, limit).await
            }
            #[cfg(test)]
            JobSource::Fixed(bytes) => Ok(bytes.clone()),
        }
    }
}

/// What a job is to do with an upload.
#[derive(Debug, Clone)]
pub struct StartImport {
    pub upload_id: String,
    pub dry_run: bool,
    pub overwrite: bool,
    /// The role new authors' accounts get; `None` is `author`.
    pub author_role: Option<String>,
    pub skip_not_permitted: bool,
}

impl ImportJobs {
    /// Jobs whose media is these bytes, whatever the file.
    #[cfg(test)]
    pub(crate) fn with_media(bytes: Vec<u8>) -> Self {
        ImportJobs {
            inner: Arc::default(),
            source: JobSource::Fixed(bytes),
        }
    }

    /// Take an export `bytes` (named `name`) from `who`, replacing their earlier one.
    pub async fn upload(
        &self,
        who: &AuthedUser,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<UploadInfo, AdminError> {
        who.require(Capability::ImportContent)?;
        if bytes.len() > MAX_EXPORT_BYTES {
            return Err(too_large());
        }
        let size = bytes.len();
        let export = tokio::task::spawn_blocking(move || parse(bytes))
            .await
            .map_err(|_| AdminError::BadRequest("the export could not be read".to_owned()))??;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let info = UploadInfo::of(&id, name, size, &export);
        let mut inner = self.lock();
        inner.expire();
        // Everyone else's: this user's earlier export is replaced, so it doesn't count,
        // and it is kept if this one is refused.
        let held: usize = inner
            .uploads
            .values()
            .filter(|u| u.owner != who.id.0)
            .map(|u| u.info.size)
            .sum();
        if held + size > MAX_HELD_BYTES {
            return Err(AdminError::Conflict(
                "too many exports are waiting to be imported on this site; try again within the hour"
                    .to_owned(),
            ));
        }
        inner.uploads.retain(|_, u| u.owner != who.id.0);
        inner.uploads.insert(
            id,
            Upload {
                owner: who.id.0,
                info: info.clone(),
                export: Arc::new(export),
                used: Instant::now(),
            },
        );
        Ok(info)
    }

    /// Start a job on one of `who`'s uploads.
    pub fn start(
        &self,
        state: &AppState,
        who: &AuthedUser,
        req: StartImport,
    ) -> Result<JobView, AdminError> {
        who.require(Capability::ImportContent)?;
        let author_role = req.author_role.unwrap_or_else(|| "author".to_owned());
        if author_role.parse::<Role>().is_err() {
            return Err(AdminError::BadRequest(format!(
                "author_role must be subscriber, contributor, author, editor or administrator, not {author_role:?}"
            ))
            .on_field("author_role"));
        }
        let mut inner = self.lock();
        inner.expire();
        let upload = inner
            .uploads
            .get_mut(&req.upload_id)
            .filter(|u| u.owner == who.id.0)
            .ok_or_else(|| {
                AdminError::NotFoundBecause(
                    "no such upload: it is another user's, or was not used for an hour and was dropped; upload the export again"
                        .to_owned(),
                )
                .on_field("upload_id")
            })?;
        upload.used = Instant::now();
        let export = Arc::clone(&upload.export);
        let upload_info = upload.info.clone();
        if inner
            .jobs
            .values()
            .any(|j| matches!(j.state, JobState::Running))
        {
            return Err(AdminError::Conflict(
                "an import is already running on this site; wait for it to finish".to_owned(),
            ));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let progress = Arc::new(Progress::default());
        let opts = Options {
            author_role,
            dry_run: req.dry_run,
            overwrite: req.overwrite,
            skip_not_permitted: req.skip_not_permitted,
            progress: Some(Arc::clone(&progress)),
        };
        let info = view::JobInfo::new(&id, who, upload_info, &opts, state.clock.now_millis());
        let (tx, rx) = watch::channel(false);
        inner.jobs.insert(
            id.clone(),
            Job {
                owner: who.id.0,
                info,
                progress,
                state: JobState::Running,
                done: rx,
                finished: None,
            },
        );
        let view = inner.jobs[&id].view(&FindingsQuery::default());
        drop(inner);
        self.spawn(state.clone(), who.clone(), export, opts, id, tx);
        Ok(view)
    }

    fn spawn(
        &self,
        state: AppState,
        who: AuthedUser,
        export: Arc<Export>,
        opts: Options,
        id: String,
        done: watch::Sender<bool>,
    ) {
        let source = self.source.clone();
        let clock = state.clock.clone();
        let run = tokio::spawn(async move { apply(&state, &who, &export, &opts, &source).await });
        let jobs = self.clone();
        tokio::spawn(async move {
            let state = match run.await {
                Ok(Ok(outcome)) => JobState::Done(Arc::new(outcome)),
                Ok(Err(e)) => JobState::Failed(format!("the import stopped: {}", describe(&e))),
                Err(e) => {
                    tracing::error!(job = %id, error = %e, "an import job panicked");
                    JobState::Failed(
                        "the import stopped unexpectedly; see the server log".to_owned(),
                    )
                }
            };
            let finished_at = clock.now_millis();
            let mut inner = jobs.lock();
            if let Some(job) = inner.jobs.get_mut(&id) {
                job.state = state;
                job.finished = Some(Instant::now());
                job.info.finished_at = Some(finished_at);
            }
            inner.trim_finished();
            drop(inner);
            let _ = done.send(true);
        });
    }

    /// Job `id`, as `who` may see it, once it finishes or `wait` passes, whichever is
    /// first. A job another user started is not found, unless `who` is an Administrator.
    pub async fn get(
        &self,
        who: &AuthedUser,
        id: &str,
        query: &FindingsQuery,
        wait: Duration,
    ) -> Result<JobView, AdminError> {
        let mut done = {
            let mut inner = self.lock();
            inner.expire();
            let job = inner
                .jobs
                .get(id)
                .filter(|j| may_see(who, j))
                .ok_or(AdminError::NotFound)?;
            job.done.clone()
        };
        if !wait.is_zero() {
            // Ends early when the job finishes; a dropped sender is a finish too.
            let _ = tokio::time::timeout(wait, done.wait_for(|d| *d)).await;
        }
        let inner = self.lock();
        let job = inner.jobs.get(id).ok_or(AdminError::NotFound)?;
        Ok(job.view(query))
    }

    /// The jobs `who` may see, newest first, without their findings.
    pub fn list(&self, who: &AuthedUser) -> Vec<JobView> {
        let mut inner = self.lock();
        inner.expire();
        let none = FindingsQuery {
            limit: Some(0),
            ..FindingsQuery::default()
        };
        let mut jobs: Vec<JobView> = inner
            .jobs
            .values()
            .filter(|j| may_see(who, j))
            .map(|j| j.view(&none))
            .collect();
        jobs.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(b.id.cmp(&a.id)));
        jobs
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Nothing here is left half-updated by a panic: take the state as it is.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn may_see(who: &AuthedUser, job: &Job) -> bool {
    job.owner == who.id.0 || who.role.has(Capability::ManageUsers)
}

impl Inner {
    /// Drop uploads unused, and jobs finished, for longer than they are kept.
    fn expire(&mut self) {
        self.uploads.retain(|_, u| u.used.elapsed() < UPLOAD_TTL);
        self.jobs
            .retain(|_, j| j.finished.is_none_or(|at| at.elapsed() < FINISHED_TTL));
    }

    /// Keep the newest [`MAX_FINISHED`] finished jobs.
    fn trim_finished(&mut self) {
        let mut finished: Vec<(Instant, String)> = self
            .jobs
            .iter()
            .filter_map(|(id, j)| j.finished.map(|at| (at, id.clone())))
            .collect();
        if finished.len() <= MAX_FINISHED {
            return;
        }
        finished.sort();
        for (_, id) in &finished[..finished.len() - MAX_FINISHED] {
            self.jobs.remove(id);
        }
    }
}

fn too_large() -> AdminError {
    AdminError::BadRequest(format!(
        "the export is larger than {} MiB; import it with the command line (ferropress-server import wordpress)",
        MAX_EXPORT_BYTES >> 20
    ))
}

/// Read `bytes` as a WordPress export.
fn parse(bytes: Vec<u8>) -> Result<Export, AdminError> {
    let xml = String::from_utf8(bytes).map_err(|_| {
        AdminError::BadRequest(
            "the file is not a WordPress export: it is not UTF-8 text".to_owned(),
        )
    })?;
    wxr::parse(&xml).map_err(|e| {
        AdminError::BadRequest(format!(
            "the file could not be read as a WordPress export: {e}"
        ))
    })
}
