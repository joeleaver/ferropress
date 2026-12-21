//! Imports started from the admin or over MCP: an export is uploaded once, then run
//! (a dry run, the import, a re-run) as **jobs** in the background, which their
//! starter watches until they finish. The admin's Import screen and MCP's
//! `import_wordpress` / `get_import_job` tools both go through here.
//!
//! * An upload is parsed when it arrives, so a file that is not a WordPress export is
//!   refused at once, and held in memory for its owner (one each: a new upload
//!   replaces theirs) for [`UPLOAD_TTL`] after it was last used.
//! * An archive of the old site's uploads folder may go with it, for a site that no
//!   longer serves its files ([`archives`]).
//! * One import runs at a time on the site: two at once would plan against the same
//!   records and both write (and a dry run beside an import would report against
//!   records changing under it). Another start meanwhile is refused with the running
//!   job ([`StartRefused::Busy`]): who started it, on what, and how far it has got,
//!   so the refused caller can wait for it or cancel it.
//! * Any Administrator may cancel a running job ([`ImportJobs::cancel`]). It stops
//!   before its next object (`super::stop`): what it imported before then stays, its
//!   report says where it stopped, and running the export again finishes it.
//! * Only Administrators import: every call takes an [`Importer`]. Each upload is its
//!   owner's; a job is visible to every Administrator, as all of them may import. A
//!   finished one is kept for [`FINISHED_TTL`] (at most [`MAX_FINISHED`] of them).
//! * All of it is in memory: a restart forgets uploads and finished jobs, and stops a
//!   running one partway, as stopping the CLI would. Running it again finishes it
//!   (re-runs are idempotent: docs/import.md).

mod archives;
mod source;
mod view;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ferropress_core::role::Role;
use ferropress_import::wxr::{self, Export};
use tokio::sync::watch;

use super::progress::Progress;
use super::{Importer, Options, Outcome, Stop, apply, describe, normalize_posts_page};
use crate::AppState;
use crate::admin::AdminError;

use source::{JobMedia, JobSource};

pub use archives::{ArchiveInfo, MAX_PART_BYTES};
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
#[derive(Clone)]
pub struct ImportJobs {
    inner: Arc<Mutex<Inner>>,
    source: JobSource,
    /// Where uploads archives are kept.
    spool_dir: Arc<PathBuf>,
    /// Held while an archive that arrived whole is read.
    reading: Arc<tokio::sync::Mutex<()>>,
}

impl Default for ImportJobs {
    fn default() -> Self {
        ImportJobs {
            inner: Arc::default(),
            source: JobSource::default(),
            spool_dir: Arc::new(std::env::temp_dir()),
            reading: Arc::default(),
        }
    }
}

#[derive(Default)]
struct Inner {
    uploads: HashMap<String, Upload>,
    archives: HashMap<String, archives::Held>,
    jobs: HashMap<String, Job>,
}

struct Upload {
    owner: u64,
    info: UploadInfo,
    export: Arc<Export>,
    used: Instant,
}

struct Job {
    info: view::JobInfo,
    progress: Arc<Progress>,
    /// Set to cancel it.
    stop: Arc<Stop>,
    state: JobState,
    done: watch::Receiver<bool>,
    finished: Option<Instant>,
}

enum JobState {
    Running,
    Done(Arc<Outcome>),
    Failed(String),
}

/// What a job is to do with an upload.
#[derive(Debug, Clone)]
pub struct StartImport {
    pub upload_id: String,
    pub dry_run: bool,
    pub overwrite: bool,
    /// Convert every unchanged post and page again ([`Options::reconvert`]).
    pub reconvert: bool,
    /// Fetch images linked from other sites into the media library
    /// ([`Options::fetch_external_images`]).
    pub fetch_external_images: bool,
    /// The role new authors' accounts get; `None` is `author`.
    pub author_role: Option<String>,
    /// The page to make the posts page, by its path on the old site
    /// ([`Options::posts_page`]); `None` or blank sets none.
    pub posts_page: Option<String>,
    /// The archive of the old site's uploads folder to read files from
    /// ([`ImportJobs::begin_archive`]); `None` fetches them all.
    pub uploads_archive_id: Option<String>,
}

impl ImportJobs {
    /// Jobs whose media is these bytes, whatever the file.
    #[cfg(test)]
    pub(crate) fn with_media(bytes: Vec<u8>) -> Self {
        ImportJobs {
            source: JobSource::Fixed(bytes),
            ..ImportJobs::default()
        }
    }

    /// Tests: jobs importing from a site that is gone, their archives kept in `dir`.
    #[cfg(test)]
    pub(crate) fn with_dead_site(dir: PathBuf) -> Self {
        ImportJobs {
            source: JobSource::Dead,
            spool_dir: Arc::new(dir),
            ..ImportJobs::default()
        }
    }

    /// Jobs whose every media download stalls until the job is cancelled.
    #[cfg(test)]
    pub(crate) fn with_stalled_media() -> Self {
        ImportJobs {
            source: JobSource::Stalled,
            ..ImportJobs::default()
        }
    }

    /// Take an export `bytes` (named `name`) from `importer`, replacing their earlier
    /// one.
    pub async fn upload(
        &self,
        importer: &Importer,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<UploadInfo, AdminError> {
        let who = importer.user();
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

    /// Start a job on one of `importer`'s uploads.
    pub fn start(
        &self,
        state: &AppState,
        importer: &Importer,
        req: StartImport,
    ) -> Result<JobView, StartRefused> {
        let who = importer.user();
        let author_role = req.author_role.unwrap_or_else(|| "author".to_owned());
        if author_role.parse::<Role>().is_err() {
            return Err(AdminError::BadRequest(format!(
                "author_role must be subscriber, contributor, author, editor or administrator, not {author_role:?}"
            ))
            .on_field("author_role")
            .into());
        }
        let posts_page = match req.posts_page.as_deref().map(normalize_posts_page) {
            None => None,
            Some(Ok(path)) => path,
            Some(Err(why)) => {
                return Err(AdminError::BadRequest(why).on_field("posts_page").into());
            }
        };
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
        let busy = inner
            .jobs
            .values()
            .find(|j| matches!(j.state, JobState::Running))
            .map(|j| j.view(&view::NO_FINDINGS));
        if let Some(running) = busy {
            return Err(StartRefused::Busy(Box::new(running)));
        }
        let archive = match req.uploads_archive_id.as_deref() {
            Some(archive) => Some(inner.ready_archive(who.id.0, archive)?),
            None => None,
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let progress = Arc::new(Progress::default());
        let stop = Arc::new(Stop::default());
        let opts = Options {
            author_role,
            dry_run: req.dry_run,
            overwrite: req.overwrite,
            reconvert: req.reconvert,
            fetch_external_images: req.fetch_external_images,
            posts_page,
            progress: Some(Arc::clone(&progress)),
            stop: Some(Arc::clone(&stop)),
        };
        let (archive_info, archive) = archive.unzip();
        let info = view::JobInfo::new(
            &id,
            who,
            upload_info,
            archive_info,
            &opts,
            state.clock.now_millis(),
        );
        let (tx, rx) = watch::channel(false);
        inner.jobs.insert(
            id.clone(),
            Job {
                info,
                progress,
                stop,
                state: JobState::Running,
                done: rx,
                finished: None,
            },
        );
        let view = inner.jobs[&id].view(&FindingsQuery::default());
        drop(inner);
        let source = JobMedia::new(self.source.clone(), archive);
        self.spawn(
            state.clone(),
            importer.clone(),
            export,
            opts,
            source,
            id,
            tx,
        );
        Ok(view)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn(
        &self,
        state: AppState,
        importer: Importer,
        export: Arc<Export>,
        opts: Options,
        source: JobMedia,
        id: String,
        done: watch::Sender<bool>,
    ) {
        let dry_run = opts.dry_run;
        let clock = state.clock.clone();
        let run =
            tokio::spawn(async move { apply(&state, &importer, &export, &opts, &source).await });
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
                let imported =
                    !dry_run && matches!(&job.state, JobState::Done(o) if o.stopped_in.is_none());
                if let Some(archive) = job.info.uploads_archive.as_ref().map(|a| a.id.clone()) {
                    // An import that finished is done with it; after a dry run, a cancel
                    // or a failure the next run needs it.
                    if imported {
                        inner.archives.remove(&archive);
                    } else if let Some(held) = inner.archives.get_mut(&archive) {
                        held.touch();
                    }
                }
            }
            inner.trim_finished();
            drop(inner);
            let _ = done.send(true);
        });
    }

    /// Job `id` (whoever started it), once it finishes or `wait` passes, whichever is
    /// first. `_importer` is the proof that the caller may import: unused otherwise,
    /// but it is what keeps a non-Administrator out.
    pub async fn get(
        &self,
        _importer: &Importer,
        id: &str,
        query: &FindingsQuery,
        wait: Duration,
    ) -> Result<JobView, AdminError> {
        let mut done = {
            let mut inner = self.lock();
            inner.expire();
            let job = inner.jobs.get(id).ok_or(AdminError::NotFound)?;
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

    /// Cancel the running job `id`, as `importer` (any Administrator may: every one of
    /// them sees every job). It stops before its next object; the answer is the job as
    /// it is now, still `running` with `cancelled_by` set until it has stopped. Asking
    /// again changes nothing. A job that has ended is a conflict.
    pub fn cancel(&self, importer: &Importer, id: &str) -> Result<JobView, AdminError> {
        let mut inner = self.lock();
        inner.expire();
        let job = inner.jobs.get(id).ok_or(AdminError::NotFound)?;
        if !matches!(job.state, JobState::Running) {
            let view = job.view(&view::NO_FINDINGS);
            return Err(AdminError::Conflict(format!(
                "that import has already ended ({}); there is nothing to cancel",
                view.status
            )));
        }
        job.stop.request(&importer.user().username);
        Ok(job.view(&view::NO_FINDINGS))
    }

    /// The site's jobs, newest first, without their findings. `_importer` is the
    /// caller's proof that they may import, as for [`ImportJobs::get`].
    pub fn list(&self, _importer: &Importer) -> Vec<JobView> {
        let mut inner = self.lock();
        inner.expire();
        let mut jobs: Vec<JobView> = inner
            .jobs
            .values()
            .map(|j| j.view(&view::NO_FINDINGS))
            .collect();
        jobs.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(b.id.cmp(&a.id)));
        jobs
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Nothing here is left half-updated by a panic: take the state as it is.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Inner {
    /// Drop uploads unused, and jobs finished, for longer than they are kept.
    fn expire(&mut self) {
        self.uploads.retain(|_, u| u.used.elapsed() < UPLOAD_TTL);
        self.archives.retain(|_, a| a.fresh());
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

/// Why a job was not started.
#[derive(Debug)]
pub enum StartRefused {
    /// Another import is running on the site: this one. The caller may wait for it, or
    /// cancel it ([`ImportJobs::cancel`]).
    Busy(Box<JobView>),
    /// The request itself was refused (no such upload, an unknown role).
    Invalid(AdminError),
}

impl From<AdminError> for StartRefused {
    fn from(e: AdminError) -> Self {
        StartRefused::Invalid(e)
    }
}

impl StartRefused {
    /// The refusal as an [`AdminError`]: a busy site is a conflict whose message says
    /// what is running, whose it is and how to end it.
    pub fn into_error(self) -> AdminError {
        match self {
            StartRefused::Busy(job) => AdminError::Conflict(busy_message(&job)),
            StartRefused::Invalid(e) => e,
        }
    }
}

/// "an import is already running on this site: jane's dry run of blog.xml, …".
pub fn busy_message(job: &JobView) -> String {
    let what = if job.dry_run { "dry run" } else { "import" };
    let at = if job.progress.step.is_empty() {
        "starting".to_owned()
    } else {
        format!(
            "at the {} step ({} of {})",
            job.progress.step, job.progress.step_number, job.progress.steps
        )
    };
    let cancelling = match &job.cancelled_by {
        Some(by) => format!("; {by} has cancelled it and it is stopping"),
        None => String::new(),
    };
    format!(
        "an import is already running on this site: {}'s {what} of {}, {at} (job {}){cancelling}; \
         wait for it to finish, or cancel it",
        job.started_by, job.upload.name, job.id
    )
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
