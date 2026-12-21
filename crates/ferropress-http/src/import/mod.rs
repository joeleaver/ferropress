//! Applying a WordPress export (`docs/import.md`, *Applying an export*): the
//! `ferropress-import` crate reads and converts it, this module writes the result
//! through the admin services as the importing user, so every write is validated and
//! authorized exactly as that user's own request would be. There is no other way in.
//! Only Administrators may import ([`Importer`]).
//!
//! The steps run in order, each needing ids from the ones before: authors, terms,
//! media, posts and pages (and then the posts page, when one is named: [`posts_page`]),
//! comments, menus, redirects. Each object's
//! [`ImportRecord`](ferropress_core::import_records::ImportRecord) makes a re-run
//! write only what changed ([`ledger`]).

mod archive;
mod authors;
mod comment_records;
mod comments;
mod content;
mod external;
mod fetch;
mod files;
mod importer;
pub mod jobs;
mod ledger;
mod media;
mod menus;
mod posts_page;
mod progress;
mod redirects;
mod stop;
mod terms;
mod typography;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use serde::Serialize;

use ferropress_import::content::AttachmentInfo;
use ferropress_import::media::AttachmentFiles;
use ferropress_import::report::{Level, Report, Subject};
use ferropress_import::urls::UrlIndex;
use ferropress_import::wxr::{Export, Item};

use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

#[cfg(test)]
pub(crate) use content::{Kind as EntryKind, stamp_for_tests};
pub use fetch::{HostPolicy, WebFetch, is_public, read_limited};
pub use importer::{Importer, ONLY_ADMINISTRATORS};
pub use ledger::Tally;
pub use posts_page::normalize as normalize_posts_page;
pub use progress::{Progress, ProgressSnapshot, STEPS};
pub use stop::Stop;

/// How an import runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// The role an imported author's new account gets.
    pub author_role: String,
    /// Convert and report everything, write nothing, fetch no media.
    pub dry_run: bool,
    /// Replace objects edited in Ferropress since the import, and bring back deleted ones.
    pub overwrite: bool,
    /// Convert every post and page again whose source is unchanged, even when the
    /// converter would not do better, and write it unless it was edited in Ferropress since
    /// the import (with `overwrite`, those too). Without it, a re-run converts again only
    /// what a newer converter carries over better (`docs/import.md`).
    pub reconvert: bool,
    /// The page that listed the posts on the old site (WordPress's `page_for_posts`,
    /// which an export does not carry), by its path there (`blog`, `news/blog`): made
    /// the posts page (`reading.page_for_posts`) once the pages are imported. `None`
    /// sets nothing ([`normalize_posts_page`] gives the form it is kept in).
    pub posts_page: Option<String>,
    /// Download each image a post or page shows from another site into the media
    /// library, and show it from there (`docs/import.md`, *Images from other sites*).
    /// Without it such an image is a link to where it is; one an earlier run fetched is
    /// shown from its media item either way.
    pub fetch_external_images: bool,
    /// Where the run reports how far it has got, if anyone watches.
    pub progress: Option<Arc<Progress>>,
    /// Set to cancel the run: it stops before its next object ([`Stop`]).
    pub stop: Option<Arc<Stop>>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            author_role: "author".to_owned(),
            dry_run: false,
            overwrite: false,
            reconvert: false,
            posts_page: None,
            fetch_external_images: false,
            progress: None,
            stop: None,
        }
    }
}

/// Where an attachment's file comes from: a local uploads folder, or its URL.
#[allow(async_fn_in_trait)]
pub trait MediaSource {
    /// The bytes of `file` (its path under the uploads folder, `2024/03/cat.jpg`) of the
    /// attachment at `url`, at most `limit` bytes. The error is shown in the report.
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String>;

    /// The bytes of the image at `url` on another site, at most `limit` bytes
    /// ([`Options::fetch_external_images`]): always from the web, under the same host
    /// policy as [`Self::fetch`]'s downloads. The default asks [`Self::fetch`] with no
    /// uploads file, which is right for a source that always downloads.
    async fn fetch_external(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        self.fetch("", url, limit).await
    }

    /// Whether the uploads this source was given hold `file`; `None` when it was given
    /// none, and every file comes from its URL. A dry run reports the ones missing.
    fn holds(&self, _file: &str) -> Option<bool> {
        None
    }
}

/// What an import did: the findings, and per kind of object what happened to each.
#[derive(Debug, Serialize)]
pub struct Outcome {
    pub source: String,
    pub dry_run: bool,
    pub report: Report,
    pub tally: BTreeMap<&'static str, Tally>,
    /// The step it was cancelled in, when it was: that step and the ones after it did
    /// not finish.
    pub stopped_in: Option<&'static str>,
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
/// the command line's credential (`cli`). `NotFoundBecause` when there is no such user,
/// and 403 ([`ONLY_ADMINISTRATORS`]) when it is not an Administrator.
pub async fn acting_as(state: &AppState, username: &str) -> Result<Importer, AdminError> {
    let user = ferropress_core::users::find_user_by(state.store.as_ref(), "slug", username)
        .await?
        .ok_or_else(|| AdminError::NotFoundBecause(format!("no user named {username:?}")))?;
    let who = crate::admin::caller_of(&user, ferropress_core::actor::Credential::Cli)?;
    Importer::authorize(&who)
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

/// The active theme's block styles, font sizes and text colours, as the converter asks
/// about them.
pub(crate) struct ThemeStyles {
    pub styles: Vec<ferropress_serve::block_styles::BlockStyleOption>,
    pub sizes: Vec<ferropress_serve::font_sizes::FontSizeOption>,
    pub colors: Vec<ferropress_serve::colors::ColorOption>,
}

impl ferropress_import::content::Styles for ThemeStyles {
    fn declares(&self, name: &str, kind: &str) -> bool {
        ferropress_serve::block_styles::declared_for(&self.styles, name, kind).is_some()
    }

    fn font_size(&self, slug: &str) -> Option<String> {
        let names = self.sizes.iter().map(|s| s.name.as_str());
        ferropress_import::content::matching_size(names, slug).map(str::to_owned)
    }

    fn color(&self, slug: &str) -> Option<String> {
        let names = self.colors.iter().map(|c| c.name.as_str());
        ferropress_import::content::matching_color(names, slug).map(str::to_owned)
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
    /// The block styles the active theme declared when the run began, which a block's
    /// look maps to (`docs/import.md`, *Block styles*).
    pub styles: ThemeStyles,
    /// Export author login → user id.
    pub authors: HashMap<String, ferropress_core::value::ObjectId>,
    /// Logins of authors whose account was deleted here since the import: their
    /// entries are left as they are (`author_deleted`).
    pub deleted_authors: HashSet<String>,
    /// (`category` | `tag`, decoded slug) → term id.
    pub terms: HashMap<(&'static str, String), u64>,
    /// Attachment id → the media item made of it.
    pub media: HashMap<u64, media::MediaRef>,
    /// The site's files, and the attachments that are among them.
    pub files: files::Files,
    /// The URL of an image from another site → the media item fetched from it.
    pub external: HashMap<String, media::MediaRef>,
    /// Post or page id → what it became.
    pub items: HashMap<u64, content::Placed>,
    /// Placeholder ids a dry run hands out for objects it would create.
    next_placeholder: u64,
    /// Whether a cancel was acted on: some object or step was left unreached. A cancel
    /// that comes when nothing is left to look at it leaves the run complete.
    halted: std::sync::atomic::AtomicBool,
}

impl Run<'_> {
    /// A dry run's stand-in id for an object it would create: counts down from the top
    /// of the id space, so it never names a real object.
    pub(super) fn placeholder(&mut self) -> u64 {
        self.next_placeholder -= 1;
        self.next_placeholder
    }

    /// Whether the run is to stop, which the caller then does: it leaves what it was
    /// about to start unreached. Each step looks before each object, so an object is
    /// written with its record or not touched at all.
    pub(super) fn stopped(&self) -> bool {
        let stop = self.opts.stop.as_ref().is_some_and(|s| s.requested());
        if stop {
            self.halted.store(true, Relaxed);
        }
        stop
    }

    /// Whether the run stops before the step `next`: it stopped within the step under
    /// way (`now` stays that step), or a cancel came between the two (`now` becomes
    /// `next`, which it leaves unreached).
    fn halts_before(&self, now: &mut &'static str, next: &'static str) -> bool {
        if self.halted.load(Relaxed) {
            return true;
        }
        *now = next;
        self.stopped()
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

/// Apply `export` as `importer`. Errors that stop the run (the store failing) are
/// returned; an object that could not be imported is a finding in the report and the
/// run goes on.
pub async fn apply<M: MediaSource>(
    state: &AppState,
    importer: &Importer,
    export: &Export,
    opts: &Options,
    source: &M,
) -> Result<Outcome, AdminError> {
    let who = importer.user();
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
        styles: ThemeStyles {
            styles: state.theme.block_styles(),
            sizes: state.theme.font_sizes(),
            colors: state.theme.colors(),
        },
        authors: HashMap::new(),
        deleted_authors: HashSet::new(),
        terms: HashMap::new(),
        media: HashMap::new(),
        files: files::Files::default(),
        external: HashMap::new(),
        items: HashMap::new(),
        next_placeholder: u64::MAX,
        halted: std::sync::atomic::AtomicBool::new(false),
    };

    let sizes = StepSizes::of(export, run.attachments.len());
    let step = |name: &'static str, total: usize| {
        if let Some(p) = &opts.progress {
            p.step(name, total);
        }
    };
    // The step under way, for the report of a cancelled run. A cancel is looked at
    // before each step as well as before each object within one; one that comes after
    // the last object of the last step is too late to leave anything out, and the run
    // ends complete.
    let mut now = "authors";
    'steps: {
        step(now, export.authors.len());
        authors::run(&mut run).await?;
        if run.halts_before(&mut now, "terms") {
            break 'steps;
        }
        step(now, sizes.terms);
        terms::run(&mut run).await?;
        if run.halts_before(&mut now, "media") {
            break 'steps;
        }
        step(now, sizes.media);
        media::run(&mut run, source).await?;
        if run.halts_before(&mut now, "entries") {
            break 'steps;
        }
        step(now, sizes.entries);
        content::run(&mut run, source).await?;
        if !run.halted.load(Relaxed) {
            posts_page::run(&mut run).await?;
        }
        if run.halts_before(&mut now, "comments") {
            break 'steps;
        }
        step(now, sizes.comments);
        comments::run(&mut run).await?;
        if run.halts_before(&mut now, "menus") {
            break 'steps;
        }
        step(now, sizes.menus);
        menus::run(&mut run).await?;
        if run.halts_before(&mut now, "redirects") {
            break 'steps;
        }
        // How many old addresses need a redirect is known only as the step finds them.
        step(now, 0);
        redirects::run(&mut run).await?;
        if !run.halted.load(Relaxed) {
            report_skipped_types(&mut run);
        }
    }
    // Even a cancelled run may have imported content, so this follows the steps either way.
    typography::run(&mut run).await?;
    let stopped_in = run.halted.load(Relaxed).then_some(now);
    if let Some(step) = stopped_in {
        report_stop(&mut run, step);
    }

    Ok(Outcome {
        source: key,
        dry_run: opts.dry_run,
        report: run.report,
        tally: run.ledger.tally,
        stopped_in,
    })
}

/// The finding that says a run was cancelled, in which step, and what that leaves.
fn report_stop(run: &mut Run<'_>, step: &'static str) {
    let by = run
        .opts
        .stop
        .as_ref()
        .and_then(|s| s.by())
        .unwrap_or_default();
    let what = if run.opts.dry_run {
        "its report covers only what it reached before then"
    } else {
        "what it imported before then stays, and running the import again finishes it"
    };
    run.report.push(
        Level::Warning,
        "import_cancelled",
        Subject::site(),
        format!("cancelled by {by} during the {step} step; {what}"),
    );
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

/// A form plugin's definitions (`wpcf7_contact_form`, `mc4wp-form`) are reported one by
/// one, as forms (`form_found`); the other types once each, with a count.
fn report_skipped_types(run: &mut Run<'_>) {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for item in &run.export.items {
        if READ_TYPES.contains(&item.post_type.as_str()) {
            continue;
        }
        if let Some(plugin) = ferropress_import::forms::post_type_plugin(&item.post_type) {
            run.report.push(
                Level::Warning,
                ferropress_import::report::FORM_FOUND,
                subject(item),
                format!(
                    "a form made by {plugin} was not imported: rebuild it as a Ferropress form"
                ),
            );
            run.ledger.count("other", ledger::Did::Skipped);
        } else {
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
        AdminError::ForbiddenBecause(m) => m.clone(),
        AdminError::NotFound => "not found".to_owned(),
        AdminError::Internal(e) => e.to_string(),
    }
}

/// Whether `e` stops the whole run rather than failing one object: the store failing
/// (an import can't go on past it), or the importing user being refused. A run acts with
/// the role its `Importer` was authorized with, which holds every capability, so a
/// refusal means a service denied an Administrator something; going on would only be
/// refused again. A refusal of one object's input is only that object's.
pub(super) fn is_fatal(e: &AdminError) -> bool {
    use ferropress_core::error::CoreError;
    match e {
        AdminError::Internal(
            CoreError::Store(_) | CoreError::Unavailable(_) | CoreError::Conflict(_),
        )
        | AdminError::Unauthorized
        | AdminError::Forbidden
        | AdminError::ForbiddenBecause(_) => true,
        AdminError::Field { error, .. } | AdminError::Problems { error, .. } => is_fatal(error),
        _ => false,
    }
}
