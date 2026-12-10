//! Applying a WordPress export (`docs/import.md`, *Applying an export*): the
//! `ferropress-import` crate reads and converts it, this module writes the result
//! through the admin services as the importing user, so every write is validated and
//! authorized exactly as that user's own request would be. There is no other way in.
//!
//! The steps run in order, each needing ids from the ones before: authors, terms,
//! media, posts and pages, comments, menus, redirects. Each object's
//! [`ImportRecord`](ferropress_core::import_records::ImportRecord) makes a re-run
//! write only what changed ([`ledger`]).

mod authors;
mod comments;
mod content;
mod fetch;
pub mod jobs;
mod ledger;
mod media;
mod menus;
mod permits;
mod progress;
mod redirects;
mod terms;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;

use ferropress_import::content::AttachmentInfo;
use ferropress_import::media::AttachmentFiles;
use ferropress_import::report::{Level, Report, Subject};
use ferropress_import::urls::UrlIndex;
use ferropress_import::wxr::{Export, Item};

use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

pub use fetch::{HostPolicy, WebFetch, is_public, read_limited};
pub use ledger::Tally;
pub use permits::{Denied, capability_name};
pub use progress::{Progress, ProgressSnapshot, STEPS};

/// How an import runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// The role an imported author's new account gets.
    pub author_role: String,
    /// Convert and report everything, write nothing, fetch no media.
    pub dry_run: bool,
    /// Replace objects edited in Ferropress since the import, and bring back deleted ones.
    pub overwrite: bool,
    /// Import what the importing user may write and skip the rest (each reported
    /// `not_permitted`). Without it, a run that would be refused anything writes nothing
    /// and answers what it would be refused ([`Outcome::stopped`]).
    pub skip_not_permitted: bool,
    /// Where the run reports how far it has got, if anyone watches.
    pub progress: Option<Arc<Progress>>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            author_role: "author".to_owned(),
            dry_run: false,
            overwrite: false,
            skip_not_permitted: false,
            progress: None,
        }
    }
}

/// Where an attachment's file comes from: a local uploads folder, or its URL.
#[allow(async_fn_in_trait)]
pub trait MediaSource {
    /// The bytes of `file` (its path under the uploads folder, `2024/03/cat.jpg`) of the
    /// attachment at `url`, at most `limit` bytes. The error is shown in the report.
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String>;
}

/// What an import did: the findings, and per kind of object what happened to each.
#[derive(Debug, Serialize)]
pub struct Outcome {
    pub source: String,
    pub dry_run: bool,
    /// The importing user may not do everything the export needs and did not choose to
    /// skip it: nothing was written, and the report and tally are the preflight's dry
    /// run, which says what a run would do and what it would be refused.
    pub stopped: bool,
    /// What the importing user may not do, by kind and capability (each object is a
    /// `not_permitted` finding in the report).
    pub not_permitted: Vec<Denied>,
    pub report: Report,
    pub tally: BTreeMap<&'static str, Tally>,
}

impl Outcome {
    /// Whether the run created or updated anything.
    pub fn wrote(&self) -> bool {
        self.tally.values().any(Tally::wrote)
    }

    /// The tally as a table for people, one kind per line.
    pub fn render_tally(&self) -> String {
        let mut out = format!(
            "{:<10} {:>8} {:>8} {:>10} {:>8} {:>10} {:>7} {:>8}\n",
            "", "created", "updated", "unchanged", "adopted", "conflicts", "failed", "skipped"
        );
        for (kind, t) in &self.tally {
            out.push_str(&format!(
                "{kind:<10} {:>8} {:>8} {:>10} {:>8} {:>10} {:>7} {:>8}\n",
                t.created, t.updated, t.unchanged, t.adopted, t.conflicts, t.failed, t.skipped
            ));
        }
        out
    }
}

/// The importing user: the account named `username`, acting with its stored role and
/// the command line's credential (`cli`). `NotFoundBecause` when there is no such user.
pub async fn acting_as(state: &AppState, username: &str) -> Result<AuthedUser, AdminError> {
    let user = ferropress_core::users::find_user_by(state.store.as_ref(), "slug", username)
        .await?
        .ok_or_else(|| AdminError::NotFoundBecause(format!("no user named {username:?}")))?;
    crate::admin::caller_of(&user, ferropress_core::actor::Credential::Cli)
}

/// The source key of an export: `wp:` and the old site's host and install path
/// (`wp:example.com/blog`), so two sites' records never mix.
pub fn source_key(export: &Export) -> String {
    let base = [&export.base_blog_url, &export.base_site_url, &export.link]
        .into_iter()
        .find(|u| !u.trim().is_empty())
        .map(|u| u.trim())
        .unwrap_or("unknown");
    let rest = base.split_once("://").map(|(_, rest)| rest).unwrap_or(base);
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        format!("wp:{host}")
    } else {
        format!("wp:{host}/{path}")
    }
}

/// Everything the steps share: the run's context and the ids each step made.
struct Run<'a> {
    pub state: &'a AppState,
    pub who: &'a AuthedUser,
    pub export: &'a Export,
    pub opts: &'a Options,
    pub ledger: ledger::Ledger,
    pub report: Report,
    pub urls: UrlIndex,
    pub attachments: Vec<AttachmentFiles>,
    pub attachment_info: HashMap<u64, AttachmentInfo>,
    pub reusable: HashMap<u64, String>,
    /// Export author login → user id.
    pub authors: HashMap<String, ferropress_core::value::ObjectId>,
    /// Logins of authors whose account was deleted here since the import: their
    /// entries are left as they are (`author_deleted`).
    pub deleted_authors: HashSet<String>,
    /// (`category` | `tag`, decoded slug) → term id.
    pub terms: HashMap<(&'static str, String), u64>,
    /// Attachment id → the media item made of it.
    pub media: HashMap<u64, media::MediaRef>,
    /// Post or page id → what it became.
    pub items: HashMap<u64, content::Placed>,
    /// What the importing user was refused.
    denied: permits::Denials,
    /// Placeholder ids a dry run hands out for objects it would create.
    next_placeholder: u64,
}

impl Run<'_> {
    /// A dry run's stand-in id for an object it would create: counts down from the top
    /// of the id space, so it never names a real object.
    pub(super) fn placeholder(&mut self) -> u64 {
        self.next_placeholder -= 1;
        self.next_placeholder
    }

    pub(super) fn push(
        &mut self,
        level: Level,
        code: &'static str,
        subject: &Subject,
        msg: impl Into<String>,
    ) {
        self.report.push(level, code, subject.clone(), msg);
    }
}

/// Apply `export` as `who`. Errors that stop the run (the store failing) are returned;
/// an object that could not be imported is a finding in the report and the run goes on.
///
/// A user who lacks a capability some import needs gets a preflight first: a dry run,
/// which finds everything they would be refused. If it finds anything and the caller
/// did not choose to skip it ([`Options::skip_not_permitted`]), nothing is written and
/// the preflight's outcome is answered, [`Outcome::stopped`].
pub async fn apply<M: MediaSource>(
    state: &AppState,
    who: &AuthedUser,
    export: &Export,
    opts: &Options,
    source: &M,
) -> Result<Outcome, AdminError> {
    let may_all = permits::IMPORT_CAPS.iter().all(|c| who.role.has(*c));
    if !opts.dry_run && !opts.skip_not_permitted && !may_all {
        let dry = Options {
            dry_run: true,
            ..opts.clone()
        };
        let pre = apply_once(state, who, export, &dry, source, true).await?;
        if !pre.not_permitted.is_empty() {
            return Ok(Outcome {
                stopped: true,
                ..pre
            });
        }
    }
    apply_once(state, who, export, opts, source, false).await
}

/// One pass over the export; `checking` when it is the permission preflight.
async fn apply_once<M: MediaSource>(
    state: &AppState,
    who: &AuthedUser,
    export: &Export,
    opts: &Options,
    source: &M,
    checking: bool,
) -> Result<Outcome, AdminError> {
    let key = source_key(export);
    let mut ledger = ledger::Ledger::load(state, &key, opts.dry_run, opts.overwrite).await?;
    ledger.progress = opts.progress.clone();
    let mut report = Report::default();
    let attachments = attachment_files(export, &mut report);
    let urls = UrlIndex::build(export, &attachments);
    let mut run = Run {
        state,
        who,
        export,
        opts,
        ledger,
        report,
        urls,
        attachment_info: attachment_info(export),
        reusable: export
            .items
            .iter()
            .filter(|i| i.post_type == "wp_block")
            .map(|i| (i.id, i.content.clone()))
            .collect(),
        attachments,
        authors: HashMap::new(),
        deleted_authors: HashSet::new(),
        terms: HashMap::new(),
        media: HashMap::new(),
        items: HashMap::new(),
        denied: permits::Denials::default(),
        next_placeholder: u64::MAX,
    };

    let sizes = StepSizes::of(export, run.attachments.len());
    let step = |name: &'static str, total: usize| {
        if let Some(p) = &opts.progress {
            p.step(checking, name, total);
        }
    };
    step("authors", export.authors.len());
    authors::run(&mut run).await?;
    step("terms", sizes.terms);
    terms::run(&mut run).await?;
    step("media", sizes.media);
    media::run(&mut run, source).await?;
    step("entries", sizes.entries);
    content::run(&mut run).await?;
    step("comments", sizes.comments);
    comments::run(&mut run).await?;
    step("menus", sizes.menus);
    menus::run(&mut run).await?;
    // How many old addresses need a redirect is known only as the step finds them.
    step("redirects", 0);
    redirects::run(&mut run).await?;
    report_skipped_types(&mut run);

    Ok(Outcome {
        source: key,
        dry_run: opts.dry_run,
        stopped: false,
        not_permitted: run.denied.into_list(),
        report: run.report,
        tally: run.ledger.tally,
    })
}

/// About how many objects each step has, for progress: what a step counts can differ
/// a little (an item it leaves out, a term it finds twice), and the count grows to fit.
struct StepSizes {
    terms: usize,
    media: usize,
    entries: usize,
    comments: usize,
    menus: usize,
}

impl StepSizes {
    fn of(export: &Export, media: usize) -> Self {
        let menus = export
            .terms
            .iter()
            .filter(|t| t.taxonomy == "nav_menu")
            .count();
        let entries = || {
            export
                .items
                .iter()
                .filter(|i| i.post_type == "post" || i.post_type == "page")
        };
        StepSizes {
            terms: export.terms.len() - menus,
            media,
            entries: entries().count(),
            comments: entries().map(|i| i.comments.len()).sum(),
            menus,
        }
    }
}

/// Every attachment's files, with what its metadata got wrong reported.
fn attachment_files(export: &Export, report: &mut Report) -> Vec<AttachmentFiles> {
    let mut out = Vec::new();
    for item in export.items.iter().filter(|i| i.post_type == "attachment") {
        let (files, errors) = AttachmentFiles::from_item(item);
        for e in errors {
            report.push(
                Level::Warning,
                "attachment_metadata_unreadable",
                subject(item),
                format!("{}: {}", e.key, e.why),
            );
        }
        out.push(files);
    }
    out
}

fn attachment_info(export: &Export) -> HashMap<u64, AttachmentInfo> {
    export
        .items
        .iter()
        .filter(|i| i.post_type == "attachment")
        .map(|i| {
            let file = i
                .meta("_wp_attached_file")
                .unwrap_or(i.attachment_url.as_str());
            (
                i.id,
                AttachmentInfo {
                    parent: i.parent,
                    menu_order: i.menu_order,
                    caption: i.excerpt.clone(),
                    alt: i
                        .meta("_wp_attachment_image_alt")
                        .unwrap_or_default()
                        .to_owned(),
                    is_image: media::is_image_name(file),
                },
            )
        })
        .collect()
}

/// The item types the import reads; the rest are reported once per type.
const READ_TYPES: &[&str] = &[
    "post",
    "page",
    "attachment",
    "wp_block",
    "nav_menu_item",
    // Revisions, global styles, templates and navigation entities of the block theme
    // are the editor's own machinery, not content.
    "revision",
    "wp_global_styles",
    "wp_template",
    "wp_template_part",
    "wp_navigation",
    "custom_css",
    "customize_changeset",
    "oembed_cache",
    "user_request",
    "wp_font_family",
    "wp_font_face",
];

fn report_skipped_types(run: &mut Run<'_>) {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for item in &run.export.items {
        if !READ_TYPES.contains(&item.post_type.as_str()) {
            *counts.entry(item.post_type.as_str()).or_default() += 1;
        }
    }
    for (ty, n) in counts {
        run.report.push(
            Level::Warning,
            "post_type_skipped",
            Subject::new("type", None, ty),
            format!("{n} item(s) of a type Ferropress has no place for; not imported"),
        );
        for _ in 0..n {
            run.ledger.count("other", ledger::Did::Skipped);
        }
    }
}

/// The report subject for an item.
pub(super) fn subject(item: &Item) -> Subject {
    let label = if item.title.trim().is_empty() {
        format!("(untitled {})", item.post_type)
    } else {
        item.title.clone()
    };
    Subject::new(item.post_type.clone(), Some(item.id), label)
}

/// A WordPress slug, percent-decoded (WordPress stores non-ASCII slugs encoded).
pub(super) fn decode_slug(slug: &str) -> String {
    percent_encoding::percent_decode_str(slug.trim())
        .decode_utf8_lossy()
        .into_owned()
}

/// A service's refusal in words, for the report or a command's error.
pub fn describe(e: &AdminError) -> String {
    match e {
        AdminError::BadRequest(m) | AdminError::Conflict(m) | AdminError::NotFoundBecause(m) => {
            m.clone()
        }
        AdminError::Field { field, error } => format!("{field}: {}", describe(error)),
        AdminError::Problems { error, .. } => describe(error),
        AdminError::Unauthorized => "not signed in".to_owned(),
        AdminError::Forbidden => "not allowed for the importing user".to_owned(),
        AdminError::NotFound => "not found".to_owned(),
        AdminError::Internal(e) => e.to_string(),
    }
}

/// Whether `e` stops the whole run rather than failing one object: the store failing
/// (an import can't go on past it), or the importing user not being allowed what every
/// object of the kind needs. A refusal of one object's input is only that object's.
pub(super) fn is_fatal(e: &AdminError) -> bool {
    use ferropress_core::error::CoreError;
    match e {
        AdminError::Internal(
            CoreError::Store(_) | CoreError::Unavailable(_) | CoreError::Conflict(_),
        )
        | AdminError::Unauthorized
        | AdminError::Forbidden => true,
        AdminError::Field { error, .. } | AdminError::Problems { error, .. } => is_fatal(error),
        _ => false,
    }
}
