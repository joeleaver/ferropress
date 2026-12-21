//! What the admin and MCP see of an upload and a job.

use std::collections::BTreeMap;

use ferropress_import::report::{Finding, Level};
use ferropress_import::wxr::Export;
use serde::{Deserialize, Serialize};

use super::{ArchiveInfo, Job, JobState};
use crate::admin::AuthedUser;
use crate::import::progress::ProgressSnapshot;
use crate::import::{Options, Tally};

/// The most findings one answer carries; page through the rest.
pub const MAX_FINDINGS_PAGE: usize = 500;
/// How many an answer carries when the caller does not say.
pub const DEFAULT_FINDINGS_PAGE: usize = 100;

/// An export held for import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UploadInfo {
    /// What a job is started with (`upload_id`).
    pub id: String,
    /// The file's name as uploaded.
    pub name: String,
    /// Its size in bytes.
    pub size: usize,
    /// The WordPress site's title and address.
    pub title: String,
    pub site_url: String,
    pub counts: ExportCounts,
}

/// What an export holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ExportCounts {
    pub authors: usize,
    /// Categories, tags and other terms (not menus).
    pub terms: usize,
    pub posts: usize,
    pub pages: usize,
    /// Attachments: the images and other files.
    pub media: usize,
    pub comments: usize,
    pub menus: usize,
}

impl UploadInfo {
    pub(super) fn of(id: &str, name: &str, size: usize, export: &Export) -> Self {
        let mut counts = ExportCounts {
            authors: export.authors.len(),
            ..ExportCounts::default()
        };
        for term in &export.terms {
            if term.taxonomy == "nav_menu" {
                counts.menus += 1;
            } else {
                counts.terms += 1;
            }
        }
        for item in &export.items {
            match item.post_type.as_str() {
                "post" => counts.posts += 1,
                "page" => counts.pages += 1,
                "attachment" => counts.media += 1,
                _ => continue,
            }
            counts.comments += item.comments.len();
        }
        UploadInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            size,
            title: export.title.clone(),
            site_url: export.link.clone(),
            counts,
        }
    }
}

/// Which findings an answer carries: `limit` of them from `offset`, of one level or
/// all. Findings are in the order the import made them (by step, then by object).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FindingsQuery {
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub limit: Option<usize>,
    /// `error`, `warning` or `note`; omitted, all of them.
    #[serde(default)]
    pub level: Option<String>,
}

/// A query for no findings: a job's state and counts alone.
pub(super) const NO_FINDINGS: FindingsQuery = FindingsQuery {
    offset: None,
    limit: Some(0),
    level: None,
};

/// A job as its watchers see it.
#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub id: String,
    /// `running`, `done`, `cancelled` (stopped partway, with the result of what it did
    /// before then) or `failed`.
    pub status: &'static str,
    /// Who started it (their login name).
    pub started_by: String,
    /// Who cancelled it, once someone has: while it is still `running`, it is stopping.
    /// None once it is `done`: the cancel came after its last object, too late to leave
    /// anything out.
    pub cancelled_by: Option<String>,
    pub upload: UploadInfo,
    /// The uploads archive it reads files from, if it was given one.
    pub uploads_archive: Option<ArchiveInfo>,
    pub dry_run: bool,
    pub overwrite: bool,
    /// Whether it converts every unchanged post and page again.
    pub reconvert: bool,
    /// Whether it fetches images linked from other sites into the media library.
    pub fetch_external_images: bool,
    pub author_role: String,
    /// The page it makes the posts page, by its path on the old site (`news/blog`).
    pub posts_page: Option<String>,
    /// Epoch milliseconds.
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// How far it has got; the last step's when it is over.
    pub progress: ProgressSnapshot,
    /// Why it stopped, when it failed.
    pub error: Option<String>,
    /// What it did, when it is done.
    pub result: Option<ResultView>,
}

/// What a finished import did.
#[derive(Debug, Clone, Serialize)]
pub struct ResultView {
    /// Whether it changed anything on the site.
    pub wrote: bool,
    /// Per kind of object (`author`, `term`, `media`, `post`, `page`, `comment`,
    /// `menu`, `redirect`): created, updated, unchanged, adopted, conflicts, failed,
    /// skipped.
    pub tally: BTreeMap<&'static str, Tally>,
    /// How many findings of each level.
    pub errors: usize,
    pub warnings: usize,
    pub notes: usize,
    /// Each finding code with its level and how many times it came up, most common
    /// first within a level, errors first.
    pub codes: Vec<CodeCount>,
    /// The findings this answer's query matches, and the page of them it carries.
    pub findings_total: usize,
    pub findings_offset: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeCount {
    pub code: &'static str,
    pub level: Level,
    pub count: usize,
}

/// What a job was started with, as kept beside it.
pub(super) struct JobInfo {
    id: String,
    started_by: String,
    upload: UploadInfo,
    pub(super) uploads_archive: Option<ArchiveInfo>,
    dry_run: bool,
    overwrite: bool,
    reconvert: bool,
    fetch_external_images: bool,
    author_role: String,
    posts_page: Option<String>,
    started_at: i64,
    pub(super) finished_at: Option<i64>,
}

impl JobInfo {
    pub(super) fn new(
        id: &str,
        who: &AuthedUser,
        upload: UploadInfo,
        uploads_archive: Option<ArchiveInfo>,
        opts: &Options,
        now: i64,
    ) -> Self {
        JobInfo {
            id: id.to_owned(),
            started_by: who.username.clone(),
            upload,
            uploads_archive,
            dry_run: opts.dry_run,
            overwrite: opts.overwrite,
            reconvert: opts.reconvert,
            fetch_external_images: opts.fetch_external_images,
            author_role: opts.author_role.clone(),
            posts_page: opts.posts_page.clone(),
            started_at: now,
            finished_at: None,
        }
    }
}

impl Job {
    pub(super) fn view(&self, query: &FindingsQuery) -> JobView {
        let i = &self.info;
        let (status, error, result) = match &self.state {
            JobState::Running => ("running", None, None),
            JobState::Failed(e) => ("failed", Some(e.clone()), None),
            JobState::Done(o) => {
                let status = if o.stopped_in.is_some() {
                    "cancelled"
                } else {
                    "done"
                };
                (status, None, Some(result(o, query)))
            }
        };
        JobView {
            id: i.id.clone(),
            status,
            started_by: i.started_by.clone(),
            cancelled_by: self.stop.by().filter(|_| status != "done"),
            upload: i.upload.clone(),
            uploads_archive: i.uploads_archive.clone(),
            dry_run: i.dry_run,
            overwrite: i.overwrite,
            reconvert: i.reconvert,
            fetch_external_images: i.fetch_external_images,
            author_role: i.author_role.clone(),
            posts_page: i.posts_page.clone(),
            started_at: i.started_at,
            finished_at: i.finished_at,
            progress: self.progress.snapshot(),
            error,
            result,
        }
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Error => "error",
        Level::Warning => "warning",
        Level::Note => "note",
    }
}

fn result(o: &crate::import::Outcome, query: &FindingsQuery) -> ResultView {
    let findings = &o.report.findings;
    let mut codes: BTreeMap<(std::cmp::Reverse<Level>, &'static str), usize> = BTreeMap::new();
    for f in findings {
        *codes
            .entry((std::cmp::Reverse(f.level), f.code))
            .or_default() += 1;
    }
    let mut codes: Vec<CodeCount> = codes
        .into_iter()
        .map(|((level, code), count)| CodeCount {
            code,
            level: level.0,
            count,
        })
        .collect();
    codes.sort_by(|a, b| b.level.cmp(&a.level).then(b.count.cmp(&a.count)));
    let matching: Vec<&Finding> = findings
        .iter()
        .filter(|f| {
            query
                .level
                .as_deref()
                .is_none_or(|l| l == level_name(f.level))
        })
        .collect();
    let offset = query.offset.unwrap_or(0).min(matching.len());
    let limit = query
        .limit
        .unwrap_or(DEFAULT_FINDINGS_PAGE)
        .min(MAX_FINDINGS_PAGE);
    ResultView {
        wrote: !o.dry_run && o.wrote(),
        tally: o.tally.clone(),
        errors: o.report.count(Level::Error),
        warnings: o.report.count(Level::Warning),
        notes: o.report.count(Level::Note),
        codes,
        findings_total: matching.len(),
        findings_offset: offset,
        findings: matching
            .into_iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect(),
    }
}
