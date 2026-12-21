//! Uploads archives given beside an export (`docs/import.md`, *An uploads archive*):
//! sent in parts, held on disk for their owner, read by the jobs started with them.
//!
//! * An archive is announced with its size, then sent as parts of at most
//!   [`MAX_PART_BYTES`], in order, each saying where it starts. So a request stays small
//!   enough to buffer (and for a proxy in front of the site), an MCP call can carry one,
//!   and a part whose answer was lost is sent again without harm.
//! * It is one unnamed temporary file ([`super::super::archive`]) in the spool folder,
//!   which the server sets to the folder its media files are in: that disk has room for
//!   the site's uploads, where the system's temporary folder may be memory.
//! * One archive per user: a new one replaces theirs. It is dropped when an import with
//!   it finishes, when its owner removes it, and [`UPLOAD_TTL`] after it was last used (a
//!   task sees to that, as gigabytes must not wait for the next request). One whose
//!   import was cancelled or failed is kept that long, so running it again can finish.
//!   Dropping closes the file, which frees it; so does the server's end, however it ends.

use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Weak};

use axum::body::Bytes;
use serde::Serialize;

use super::super::archive::{MAX_ARCHIVE_BYTES, UploadsArchive, spool_file};
use super::*;
// Tokio's clock, which the timer below sleeps by (and a test can move).
use tokio::time::Instant;

/// The largest part of an archive one request carries.
pub const MAX_PART_BYTES: usize = 16 << 20;
/// The most the archives held for all users may take together.
const MAX_HELD_ARCHIVE_BYTES: u64 = 2 * MAX_ARCHIVE_BYTES;

/// An uploads archive as its owner sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArchiveInfo {
    /// What a job is started with (`uploads_archive_id`).
    pub id: String,
    /// The file's name as uploaded.
    pub name: String,
    /// Its size in bytes, as announced.
    pub size: u64,
    /// How many of them have arrived: where the next part starts.
    pub received: u64,
    /// Whether it has arrived whole and was read: a job can use it.
    pub ready: bool,
    /// How many files it holds, once `ready`.
    pub files: Option<usize>,
}

/// An archive held for its owner.
pub(super) struct Held {
    owner: u64,
    pub(super) info: ArchiveInfo,
    used: Instant,
    /// The file the parts are written to; one part at a time. Taken once it is whole.
    parts: Arc<tokio::sync::Mutex<Option<std::fs::File>>>,
    /// Set when `info.ready`.
    pub(super) archive: Option<Arc<UploadsArchive>>,
}

impl Held {
    pub(super) fn fresh(&self) -> bool {
        self.used.elapsed() < UPLOAD_TTL
    }

    pub(super) fn touch(&mut self) {
        self.used = Instant::now();
    }
}

fn gone() -> AdminError {
    AdminError::NotFoundBecause(
        "no such uploads archive: it is another user's, its import has finished, or it was \
         not used for an hour and was dropped; upload it again"
            .to_owned(),
    )
}

/// A fault of the disk the archive is kept on: said, since a full disk is the likely one
/// and an Administrator can act on it.
fn not_kept(e: impl std::fmt::Display) -> AdminError {
    tracing::error!(error = %e, "an uploads archive could not be kept");
    AdminError::Conflict(format!(
        "the server could not keep the uploads archive (is its disk full?): {e}"
    ))
}

impl ImportJobs {
    /// Keep uploads archives in `dir`, which should be on the disk the media files are
    /// on (the default is the system's temporary folder).
    pub fn with_spool_dir(mut self, dir: PathBuf) -> Self {
        self.spool_dir = Arc::new(dir);
        self
    }

    /// Announce an archive of `size` bytes named `name`, replacing `importer`'s earlier
    /// one. Its parts follow ([`Self::add_to_archive`]).
    pub async fn begin_archive(
        &self,
        importer: &Importer,
        name: &str,
        size: u64,
    ) -> Result<ArchiveInfo, AdminError> {
        let owner = importer.user().id.0;
        if size == 0 {
            return Err(AdminError::BadRequest("the archive is empty".to_owned()).on_field("size"));
        }
        if size > MAX_ARCHIVE_BYTES {
            return Err(AdminError::BadRequest(format!(
                "the uploads archive is larger than {} GiB; split it into several and import \
                 once with each, or use the command line (ferropress-server import wordpress \
                 --uploads-dir)",
                MAX_ARCHIVE_BYTES >> 30
            ))
            .on_field("size"));
        }
        let dir = Arc::clone(&self.spool_dir);
        let file = tokio::task::spawn_blocking(move || spool_file(&dir))
            .await
            .map_err(not_kept)?
            .map_err(not_kept)?;
        let info = ArchiveInfo {
            id: uuid::Uuid::new_v4().simple().to_string(),
            name: name.to_owned(),
            size,
            received: 0,
            ready: false,
            files: None,
        };
        {
            let mut inner = self.lock();
            inner.expire();
            let held: u64 = inner
                .archives
                .values()
                .filter(|a| a.owner != owner)
                .map(|a| a.info.size)
                .sum();
            if held + size > MAX_HELD_ARCHIVE_BYTES {
                return Err(AdminError::Conflict(
                    "too many uploads archives are waiting to be imported on this site; try again within the hour"
                        .to_owned(),
                ));
            }
            inner.archives.retain(|_, a| a.owner != owner);
            inner.archives.insert(
                info.id.clone(),
                Held {
                    owner,
                    info: info.clone(),
                    used: Instant::now(),
                    parts: Arc::new(tokio::sync::Mutex::new(Some(file))),
                    archive: None,
                },
            );
        }
        tokio::spawn(drop_when_unused(
            Arc::downgrade(&self.inner),
            info.id.clone(),
        ));
        Ok(info)
    }

    /// Add `bytes`, which start at `offset`, to `importer`'s archive `id`. The part that
    /// completes it also has it read: an archive that is refused is dropped, and the
    /// error says why. The part before the next one sent again changes nothing.
    pub async fn add_to_archive(
        &self,
        importer: &Importer,
        id: &str,
        offset: u64,
        bytes: Bytes,
    ) -> Result<ArchiveInfo, AdminError> {
        if bytes.len() > MAX_PART_BYTES {
            return Err(AdminError::BadRequest(format!(
                "a part of the archive may be at most {} MiB",
                MAX_PART_BYTES >> 20
            )));
        }
        let owner = importer.user().id.0;
        let jobs = self.clone();
        let id = id.to_owned();
        // On a task of its own: a caller who hangs up mid-part leaves the part written
        // and counted, or neither.
        tokio::spawn(async move { jobs.add_part(owner, &id, offset, bytes).await })
            .await
            .map_err(not_kept)?
    }

    async fn add_part(
        &self,
        owner: u64,
        id: &str,
        offset: u64,
        bytes: Bytes,
    ) -> Result<ArchiveInfo, AdminError> {
        let parts = {
            let mut inner = self.lock();
            inner.expire();
            Arc::clone(&inner.archive_of(owner, id)?.parts)
        };
        let mut file = parts.lock().await;
        // Read under the parts' lock: no other part is being written now.
        let info = {
            let mut inner = self.lock();
            let held = inner.archive_of(owner, id)?;
            held.touch();
            held.info.clone()
        };
        let end = offset.saturating_add(bytes.len() as u64);
        if end == info.received && !bytes.is_empty() {
            return Ok(info);
        }
        if offset != info.received {
            return Err(AdminError::Conflict(format!(
                "the server has the first {} of the archive's {} bytes; the next part starts there, not at {offset}",
                info.received, info.size
            ))
            .on_field("offset"));
        }
        if end > info.size {
            return Err(AdminError::BadRequest(format!(
                "this part runs past the {} bytes the archive was said to have",
                info.size
            ))
            .on_field("size"));
        }
        let Some(mut writing) = file.take() else {
            // Whole and read already: an empty part at its end.
            return Ok(info);
        };
        let whole = end == info.size;
        let dir = Arc::clone(&self.spool_dir);
        let written = tokio::task::spawn_blocking(move || {
            // Where the part goes is said each time: one that failed partway is written
            // over by the next try.
            writing
                .seek(SeekFrom::Start(offset))
                .and_then(|_| writing.write_all(&bytes))
                .map_err(|e| (Some(writing.try_clone()), not_kept(e)))?;
            if !whole {
                return Ok((Some(writing), None));
            }
            UploadsArchive::open(writing, &dir)
                .map(|a| (None, Some(Arc::new(a))))
                .map_err(|why| (None, AdminError::BadRequest(why)))
        })
        .await
        // A panic took the file with it: refused like an archive that can't be read.
        .unwrap_or_else(|e| Err((None, not_kept(e))));
        let mut inner = self.lock();
        match written {
            Ok((writing, archive)) => {
                *file = writing;
                let held = inner.archive_of(owner, id)?;
                held.touch();
                held.info.received = end;
                held.info.ready = archive.is_some();
                held.info.files = archive.as_ref().map(|a| a.files());
                held.archive = archive;
                Ok(held.info.clone())
            }
            Err((writing, e)) => {
                match writing {
                    Some(Ok(writing)) => *file = Some(writing),
                    // Refused, or its file is lost: nothing more can be done with it.
                    _ => {
                        inner.archives.remove(id);
                    }
                }
                Err(e)
            }
        }
    }

    /// Drop `importer`'s archive `id`. A job reading it keeps it until it ends.
    pub fn drop_archive(&self, importer: &Importer, id: &str) -> Result<(), AdminError> {
        let mut inner = self.lock();
        inner.expire();
        inner.archive_of(importer.user().id.0, id)?;
        inner.archives.remove(id);
        Ok(())
    }

    /// How many archives are held (the tests' look at what is left).
    #[cfg(test)]
    pub(crate) fn archives_held(&self) -> usize {
        self.lock().archives.len()
    }
}

impl Inner {
    /// `owner`'s archive `id`.
    pub(super) fn archive_of(&mut self, owner: u64, id: &str) -> Result<&mut Held, AdminError> {
        self.archives
            .get_mut(id)
            .filter(|a| a.owner == owner)
            .ok_or_else(gone)
    }

    /// The archive a job is to read, which must have arrived whole.
    pub(super) fn ready_archive(
        &mut self,
        owner: u64,
        id: &str,
    ) -> Result<(ArchiveInfo, Arc<UploadsArchive>), AdminError> {
        let held = self.archive_of(owner, id).map_err(|e| AdminError::Field {
            field: "uploads_archive_id".into(),
            error: Box::new(e),
        })?;
        held.touch();
        match &held.archive {
            Some(archive) => Ok((held.info.clone(), Arc::clone(archive))),
            None => Err(AdminError::Conflict(format!(
                "the uploads archive has not arrived whole: {} of {} bytes; send the rest first",
                held.info.received, held.info.size
            ))
            .on_field("uploads_archive_id")),
        }
    }
}

/// Drop archive `id` once it has gone unused for [`UPLOAD_TTL`]. Ends with it, or with
/// the site.
async fn drop_when_unused(inner: Weak<Mutex<Inner>>, id: String) {
    loop {
        let wait = {
            let Some(inner) = inner.upgrade() else { return };
            let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(held) = inner.archives.get(&id) else {
                return;
            };
            let left = UPLOAD_TTL.saturating_sub(held.used.elapsed());
            if left.is_zero() {
                inner.archives.remove(&id);
                return;
            }
            left
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::AuthedUser;
    use ferropress_core::actor::Credential;
    use ferropress_core::role::Role;
    use ferropress_core::value::ObjectId;

    fn importer(id: u64) -> Importer {
        Importer::authorize(&AuthedUser {
            id: ObjectId(id),
            role: Role::Administrator,
            username: format!("admin{id}"),
            display_name: String::new(),
            credential: Credential::Cli,
        })
        .unwrap()
    }

    /// Nobody asks anything of the site: the archive goes by itself, an hour after its
    /// last use rather than its first.
    #[tokio::test]
    async fn an_unused_archive_is_dropped_without_a_request() {
        let jobs = ImportJobs::default();
        let who = importer(1);
        let up = jobs.begin_archive(&who, "u.zip", 10).await.unwrap();
        let part = Bytes::from_static(b"12345");
        // Let the timer start before the clock is moved.
        tokio::task::yield_now().await;
        tokio::time::pause();
        tokio::time::advance(UPLOAD_TTL / 2).await;
        tokio::time::resume();
        jobs.add_to_archive(&who, &up.id, 0, part).await.unwrap();
        tokio::time::pause();
        tokio::time::advance(UPLOAD_TTL * 3 / 4).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(jobs.archives_held(), 1, "used since");
        tokio::time::advance(UPLOAD_TTL / 2).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(jobs.archives_held(), 0);
    }

    #[tokio::test]
    async fn what_all_users_hold_is_bounded_and_each_holds_one() {
        let jobs = ImportJobs::default();
        let begin = |who: u64, size| {
            let jobs = jobs.clone();
            async move { jobs.begin_archive(&importer(who), "u.zip", size).await }
        };
        assert!(begin(1, 0).await.is_err());
        assert!(begin(1, MAX_ARCHIVE_BYTES + 1).await.is_err());
        assert!(begin(1, MAX_ARCHIVE_BYTES).await.is_ok());
        assert!(begin(2, MAX_ARCHIVE_BYTES).await.is_ok());
        assert!(begin(3, 1).await.is_err(), "no room beside theirs");
        assert!(begin(2, 5).await.is_ok(), "replaces their own");
        assert!(begin(3, 1).await.is_ok());
        assert_eq!(jobs.archives_held(), 3);
    }
}
