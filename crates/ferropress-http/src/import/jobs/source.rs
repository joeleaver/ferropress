//! Where a job's media comes from: its uploads archive when it has one, else the web,
//! public addresses only.

use std::sync::Arc;

use super::super::archive::{Budget, LIMITS, UploadsArchive};
use super::super::{HostPolicy, MediaSource, WebFetch};

/// Where files are downloaded from.
#[derive(Clone, Default)]
pub(super) enum JobSource {
    #[default]
    Web,
    /// Tests: these bytes for every file, fetching nothing.
    #[cfg(test)]
    Fixed(Vec<u8>),
    /// Tests: a download that never ends, as from a host that stalls.
    #[cfg(test)]
    Stalled,
    /// Tests: an old site that is gone.
    #[cfg(test)]
    Dead,
}

impl MediaSource for JobSource {
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        match self {
            JobSource::Web => {
                let web = WebFetch {
                    policy: HostPolicy::PublicOnly,
                };
                web.fetch(file, url, limit).await
            }
            #[cfg(test)]
            JobSource::Fixed(bytes) => Ok(bytes.clone()),
            #[cfg(test)]
            JobSource::Stalled => std::future::pending().await,
            #[cfg(test)]
            JobSource::Dead => Err(format!("fetching {url}: the server answered 404")),
        }
    }
}

/// One job's media.
pub(super) struct JobMedia {
    web: JobSource,
    archive: Option<Arc<UploadsArchive>>,
    /// What the job may still unpack from the archive.
    budget: Arc<Budget>,
}

impl JobMedia {
    pub fn new(web: JobSource, archive: Option<Arc<UploadsArchive>>) -> Self {
        JobMedia {
            web,
            archive,
            budget: Arc::new(Budget::new(LIMITS.unpacked)),
        }
    }
}

impl MediaSource for JobMedia {
    /// From the archive; a file it lacks, or whose copy there can't be read, from its
    /// URL. When neither has it, the error says both.
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let Some(archive) = &self.archive else {
            return self.web.fetch(file, url, limit).await;
        };
        let read = {
            let (archive, budget) = (Arc::clone(archive), Arc::clone(&self.budget));
            let file = file.to_owned();
            tokio::task::spawn_blocking(move || archive.read(&file, limit, &budget))
                .await
                .map_err(|e| e.to_string())?
        };
        let why = match read {
            Some(Ok(bytes)) => return Ok(bytes),
            Some(Err(why)) => format!("{file} in the uploads archive could not be used: {why}"),
            None => format!("{file} is not in the uploads archive"),
        };
        self.web
            .fetch(file, url, limit)
            .await
            .map_err(|e| format!("{why}; {e}"))
    }

    async fn fetch_external(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        self.web.fetch_external(url, limit).await
    }

    fn holds(&self, file: &str) -> Option<bool> {
        self.archive.as_ref().map(|a| a.has(file))
    }
}
