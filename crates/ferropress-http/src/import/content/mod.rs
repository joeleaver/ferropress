//! Posts and pages. Links between them need each one's new path before any is written,
//! so every path is worked out first (the slug; a page's under its parent's), each body
//! is converted against them, and the entries are written parents first. An entry
//! whose path turned out different (a slug taken, an entry that failed) leaves the
//! bodies that link to it converted against the wrong path: those are converted
//! again and saved.

mod paths;
mod reconvert;
mod request;
mod source;
mod write;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use ferropress_core::value::{TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_import::content::version::Summary;
use ferropress_import::content::{self as convert, CONVERTER_VERSION, Context, Converted, Resolve};
use ferropress_import::report::{Issue, Level};
use ferropress_import::urls::{LinkTarget, UrlIndex};

use super::files::Files;
use super::ledger::{ConverterMark, Did, Plan};
use super::media::MediaRef;
use super::{MediaSource, Run, describe, is_fatal};
use crate::admin::AdminError;
use crate::admin::publish_date::site_zone;
use request::{build_request, links_hash, main_fingerprint};
pub(in crate::import) use source::Entry;
pub(crate) use source::Kind;
pub(super) use source::wall_clock;
use write::Request;

/// The longest excerpt Ferropress keeps, in characters.
pub(super) const EXCERPT_MAX_CHARS: usize = 1000;

/// What an imported post or page became.
#[derive(Debug, Clone)]
pub(super) struct Placed {
    pub kind: Kind,
    pub id: u64,
    /// Its path on the new site (`/hello-world`, `/about/team`).
    pub path: String,
}

/// Rewrites old-site links against the paths and media known so far, remembering
/// which entries and attachments it was asked about and what it answered.
struct Resolver<'r> {
    media: &'r HashMap<u64, MediaRef>,
    external: &'r HashMap<String, MediaRef>,
    paths: &'r HashMap<u64, String>,
    urls: &'r UrlIndex,
    files: &'r Files,
    asked: RefCell<BTreeMap<u64, Option<String>>>,
    media_asked: RefCell<BTreeMap<u64, Option<String>>>,
    external_asked: RefCell<BTreeMap<String, Option<String>>>,
    /// Links a site file answers → where.
    files_linked: RefCell<BTreeMap<String, String>>,
}

impl Resolve for Resolver<'_> {
    fn media(&self, attachment: u64) -> Option<String> {
        let token = self.media.get(&attachment).map(|m| m.token.clone());
        self.media_asked
            .borrow_mut()
            .insert(attachment, token.clone());
        token
    }

    fn upload(&self, _file: &str) -> Option<String> {
        // Uploads no attachment claims are not fetched (`media_unresolved`).
        None
    }

    fn item_path(&self, item: u64) -> Option<String> {
        let path = self.paths.get(&item).cloned();
        self.asked.borrow_mut().insert(item, path.clone());
        path
    }

    fn external(&self, url: &str) -> Option<String> {
        let token = self.external.get(url).map(|m| m.token.clone());
        self.external_asked
            .borrow_mut()
            .insert(url.to_owned(), token.clone());
        token
    }

    fn file(&self, target: Option<&LinkTarget>, href: &str) -> Option<String> {
        let to = self.files.link(self.urls, target, href)?;
        self.files_linked
            .borrow_mut()
            .insert(href.to_owned(), to.clone());
        Some(to)
    }
}

/// A conversion and the entry paths and media it used.
struct Conversion {
    converted: Converted,
    asked: BTreeMap<u64, Option<String>>,
    media: BTreeMap<u64, Option<String>>,
    external: BTreeMap<String, Option<String>>,
    files: BTreeMap<String, String>,
}

fn convert_entry(run: &Run<'_>, entry: &Entry<'_>, paths: &HashMap<u64, String>) -> Conversion {
    let resolver = Resolver {
        media: &run.media,
        external: &run.external,
        paths,
        urls: &run.urls,
        files: &run.files,
        asked: RefCell::new(BTreeMap::new()),
        media_asked: RefCell::new(BTreeMap::new()),
        external_asked: RefCell::new(BTreeMap::new()),
        files_linked: RefCell::new(BTreeMap::new()),
    };
    let ctx = Context {
        urls: &run.urls,
        resolve: &resolver,
        attachments: &run.attachment_info,
        reusable: &run.reusable,
        item: entry.item.id,
        footnotes: entry.item.meta("footnotes"),
        styles: &run.styles,
    };
    let converted = convert::convert(&entry.item.content, &ctx);
    Conversion {
        converted,
        asked: resolver.asked.into_inner(),
        media: resolver.media_asked.into_inner(),
        external: resolver.external_asked.into_inner(),
        files: resolver.files_linked.into_inner(),
    }
}

/// An entry this run wrote, or kept as it was: what the pass over links needs.
struct Done {
    entry: usize,
    target: u64,
    /// `None` when written; for a kept entry, whether it was adopted.
    kept: Option<bool>,
    request: Request,
    asked: BTreeMap<u64, Option<String>>,
    /// The fingerprint of the source and its resolved references.
    main: String,
    /// The request's own findings (author, featured image, …).
    request_issues: Vec<Issue>,
    issues: Vec<Issue>,
    /// What the conversion reported, for its record and for judging a kept entry's.
    summary: Summary,
}

impl Done {
    fn fingerprint(&self) -> String {
        format!("{}|{}", self.main, links_hash(&self.asked))
    }

    /// This build's converter and the codes its conversion of the entry reported.
    fn mark(&self) -> ConverterMark {
        ConverterMark {
            version: CONVERTER_VERSION,
            codes: self.summary.codes.iter().map(|c| (*c).to_owned()).collect(),
        }
    }
}

/// The part of a recorded fingerprint that is the links' hash.
fn stored_links(run: &Run<'_>, kind: Kind, wp_id: u64) -> Option<String> {
    let r = run.ledger.record(kind.ledger_kind(), &wp_id.to_string())?;
    r.fingerprint.split_once('|').map(|(_, l)| l.to_owned())
}

pub(super) async fn run<M: MediaSource>(run: &mut Run<'_>, media: &M) -> Result<(), AdminError> {
    let zone = site_zone(run.state);
    let mut entries = source::select(run, &zone);
    source::report_unread_meta(run, &entries);
    super::external::prepare(run, media, &entries).await?;
    let (mut paths, renamed) = paths::settle_paths(&mut entries);
    for r in renamed {
        let e = &entries[r.index];
        run.push(
            Level::Warning,
            "slug_changed",
            &e.subject,
            format!(
                "another item in the export has the address of its slug {:?}; it is {:?}",
                r.was, e.slug
            ),
        );
    }
    let mut done: Vec<Done> = Vec::new();
    for idx in paths::write_order(&entries) {
        if run.stopped() {
            break;
        }
        if let Some(d) = import_one(run, &entries[idx], idx, &mut paths).await? {
            done.push(d);
        }
    }
    // Every body converted against a path that turned out different: again. A kept
    // entry is written again when its links now resolve otherwise than when it was
    // last written (an entry it links to that failed then and was imported now).
    // A cancel is looked at only before an entry that is to be written again: one
    // with nothing to write is done (and a kept one counted), so a cancel that came
    // as the last entry was written, with none to write again, leaves nothing out of
    // this step. A cancel here leaves an entry written against a path that moved with
    // its links as written; its record says so, so the next run writes it again.
    for d in &mut done {
        let entry = &entries[d.entry];
        let stale = d
            .asked
            .iter()
            .any(|(id, used)| paths.get(id) != used.as_ref());
        let again = stale.then(|| convert_entry(run, entry, &paths));
        let asked = again.as_ref().map_or(&d.asked, |a| &a.asked);
        let rewrites = match d.kept {
            None => stale && !run.ledger.dry_run(),
            Some(adopted) => !adopted && !links_as_recorded(run, entry, asked),
        };
        if rewrites && run.stopped() {
            break;
        }
        if let Some(again) = again {
            d.request.tree = tree_json(&again.converted);
            d.summary = Summary::of(&again.converted);
            d.asked = again.asked;
            d.issues = again.converted.issues;
            d.issues.extend(d.request_issues.iter().cloned());
        }
        match d.kept {
            None => {
                if rewrites {
                    rewrite_links(run, entry, d).await?;
                }
            }
            Some(adopted) => {
                if reconvert::settle_kept(run, entry, d, adopted).await?
                    == reconvert::Settled::Halted
                {
                    break;
                }
            }
        }
    }
    for d in done {
        if d.kept.is_none() || !d.issues.is_empty() {
            let subject = entries[d.entry].subject.clone();
            run.report.extend_issues(&subject, d.issues);
        }
    }
    Ok(())
}

/// Save a written entry again with its links converted against the final paths.
async fn rewrite_links(run: &mut Run<'_>, entry: &Entry<'_>, d: &Done) -> Result<(), AdminError> {
    match write::update(run, entry.kind, d.target, d.request.clone()).await {
        Ok(_) => {
            record(run, entry, d.target, &d.fingerprint(), d.mark()).await?;
        }
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => {
            let before = run
                .ledger
                .recorded_stamp(entry.kind.ledger_kind(), &entry.item.id.to_string());
            restamp_if_written(run, entry, d.target, &before).await?;
            run.push(
                Level::Warning,
                "links_not_updated",
                &entry.subject,
                format!(
                    "its links to entries whose path changed were not updated: {}",
                    describe(&e)
                ),
            );
        }
    }
    Ok(())
}

/// After an update that failed part way (the body saved, the byline refused): record
/// what the import did write as its own, keeping the old fingerprint, so the next run
/// tries again rather than taking the import's own write for a local edit. Nothing is
/// recorded when nothing changed (`before` is the stamp from before the update).
/// Answers the entry's path as it now stands, `None` when it is gone.
async fn restamp_if_written(
    run: &mut Run<'_>,
    entry: &Entry<'_>,
    id: u64,
    before: &str,
) -> Result<Option<String>, AdminError> {
    let kind = entry.kind.ledger_kind();
    let key = entry.item.id.to_string();
    let Some(now) = write::current(run, entry.kind, id).await? else {
        return Ok(None);
    };
    let Some(fingerprint) = run.ledger.record(kind, &key).map(|r| r.fingerprint.clone()) else {
        return Ok(Some(now.path));
    };
    if now.stamp == before {
        return Ok(Some(now.path));
    }
    run.ledger
        .save(
            run.state,
            kind,
            &key,
            entry.kind.type_name(),
            id,
            &fingerprint,
            &now.stamp,
            false,
        )
        .await?;
    Ok(Some(now.path))
}

/// Say so when WordPress closed comments on an entry this run leaves as it is (edited here
/// since it was imported, say), and they are open here: visitors can still comment on it.
fn warn_comments_left_open(
    run: &mut Run<'_>,
    entry: &Entry<'_>,
    request: &write::Request,
    current: &write::Current,
) {
    if request.comments_open == Some(false) && current.comments_open {
        run.push(
            Level::Warning,
            "comments_left_open",
            &entry.subject,
            "WordPress closed its comments, but they are open here and this entry is left as it is; close them in its editor (or --overwrite to take the export's version)",
        );
    }
}

/// Whether a kept entry's links, resolving as `asked`, resolve as they did when it
/// was last written.
fn links_as_recorded(
    run: &Run<'_>,
    entry: &Entry<'_>,
    asked: &BTreeMap<u64, Option<String>>,
) -> bool {
    stored_links(run, entry.kind, entry.item.id).as_deref() == Some(links_hash(asked).as_str())
}

async fn import_one(
    run: &mut Run<'_>,
    entry: &Entry<'_>,
    idx: usize,
    paths: &mut HashMap<u64, String>,
) -> Result<Option<Done>, AdminError> {
    let kind = entry.kind;
    let ledger_kind = kind.ledger_kind();
    let wp_id = entry.item.id;
    let id_key = wp_id.to_string();

    // Converted first: what the references resolve to is part of the fingerprint.
    let conversion = convert_entry(run, entry, paths);
    let (request, request_issues) = build_request(run, entry, &conversion.converted);
    let main = main_fingerprint(entry, &request, &conversion);
    let mut issues = conversion.converted.issues.clone();
    issues.extend(request_issues.iter().cloned());
    let summary = Summary::of(&conversion.converted);
    let mut d = Done {
        entry: idx,
        target: 0,
        kept: None,
        request,
        asked: conversion.asked,
        main,
        request_issues,
        issues,
        summary,
    };

    let current = match run.ledger.record(ledger_kind, &id_key) {
        Some(r) => write::current(run, kind, r.target_id).await?,
        None => None,
    };
    // An entry whose author was deleted here since the import is left as it is: the
    // deletion gave it to someone, and rewriting it would take that back.
    if let Some(c) = &current
        && run.deleted_authors.contains(entry.item.creator.trim())
    {
        run.push(
            Level::Warning,
            "author_deleted",
            &entry.subject,
            format!(
                "its author {:?} was deleted in Ferropress since the import; left as it is (--overwrite imports the author and it again)",
                entry.item.creator.trim()
            ),
        );
        run.ledger.count(ledger_kind, Did::Conflict);
        warn_comments_left_open(run, entry, &d.request, c);
        let target = run
            .ledger
            .record(ledger_kind, &id_key)
            .map_or(0, |r| r.target_id);
        place(run, paths, wp_id, kind, target, c.path.clone());
        return Ok(None);
    }
    // The links are compared once every path is final (in `run`): the plan compares
    // the source and its resolved references only.
    let planned = format!(
        "{}|{}",
        d.main,
        stored_links(run, kind, wp_id).unwrap_or_default()
    );
    // The stamp of an entry about to be updated, as it stood.
    let mut before = String::new();
    let mut before_path = String::new();
    let plan = run.ledger.plan(
        &mut run.report,
        &entry.subject,
        ledger_kind,
        &id_key,
        &planned,
        current.as_ref().map(|c| c.stamp.as_str()),
    );
    let target = match plan {
        Plan::Keep { target, adopted } => {
            let c = current.expect("a kept entry exists");
            place(run, paths, wp_id, kind, target, c.path);
            d.target = target;
            d.kept = Some(adopted);
            return Ok(Some(d));
        }
        Plan::Conflict => {
            match current {
                Some(c) => {
                    warn_comments_left_open(run, entry, &d.request, &c);
                    place(
                        run,
                        paths,
                        wp_id,
                        kind,
                        run.ledger
                            .record(ledger_kind, &id_key)
                            .map_or(0, |r| r.target_id),
                        c.path,
                    );
                }
                None => {
                    paths.remove(&wp_id);
                }
            }
            return Ok(None);
        }
        Plan::Update { target } => {
            let c = current.expect("an updated entry exists");
            before = c.stamp.clone();
            before_path = c.path.clone();
            if c.status == "trashed" {
                run.push(
                    Level::Warning,
                    "trashed_not_updated",
                    &entry.subject,
                    "changed in the export, but in the Ferropress trash; restore it to take the changes",
                );
                run.ledger.count(ledger_kind, Did::Conflict);
                place(run, paths, wp_id, kind, target, c.path);
                return Ok(None);
            }
            Some(target)
        }
        Plan::Create => None,
    };

    if run.ledger.dry_run() {
        let (id, did) = match target {
            Some(t) => (t, Did::Updated),
            None => {
                if let Some(holder) = path_holder(run, kind, &entry.slug, paths.get(&wp_id)).await?
                {
                    slug_taken(run, entry, paths, &holder);
                    return Ok(None);
                }
                (run.placeholder(), Did::Created)
            }
        };
        run.ledger.count(ledger_kind, did);
        let path = paths.get(&wp_id).cloned().unwrap_or_default();
        place(run, paths, wp_id, kind, id, path);
        d.target = id;
        return Ok(Some(d));
    }

    let outcome = match target {
        None => write::create(run, kind, d.request.clone())
            .await
            .map(|(id, _)| (id, Did::Created)),
        Some(t) => write::update(run, kind, t, d.request.clone())
            .await
            .map(|_| (t, Did::Updated)),
    };
    let (id, did) = match outcome {
        Ok(done) => done,
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => {
            if let Some(t) = target {
                // Still placed as it stands (a save that went through before the
                // failure may have moved it), so its children and links keep it.
                let path = restamp_if_written(run, entry, t, &before).await?;
                place(run, paths, wp_id, kind, t, path.unwrap_or(before_path));
            }
            if target.is_none() && is_slug_conflict(&e) {
                slug_taken(run, entry, paths, &describe(&e));
            } else {
                run.push(
                    Level::Error,
                    "item_failed",
                    &entry.subject,
                    format!("not imported: {}", describe(&e)),
                );
                run.ledger.count(ledger_kind, Did::Failed);
                if target.is_none() {
                    paths.remove(&wp_id);
                }
            }
            return Ok(None);
        }
    };
    if entry.trashed
        && let Err(e) = write::trash(run, kind, id).await
    {
        if is_fatal(&e) {
            return Err(e);
        }
        run.push(
            Level::Warning,
            "not_trashed",
            &entry.subject,
            format!(
                "in the WordPress trash, but could not be moved to Ferropress's: {}",
                describe(&e)
            ),
        );
    }
    run.ledger.count(ledger_kind, did);
    let path = record(run, entry, id, &d.fingerprint(), d.mark()).await?;
    place(run, paths, wp_id, kind, id, path);
    d.target = id;
    Ok(Some(d))
}

/// Save the entry's record from how it now stands, with the converter that made its
/// body (`mark`); answers its path.
async fn record(
    run: &mut Run<'_>,
    entry: &Entry<'_>,
    id: u64,
    fingerprint: &str,
    mark: ConverterMark,
) -> Result<String, AdminError> {
    let c = write::current(run, entry.kind, id)
        .await?
        .ok_or(AdminError::NotFound)?;
    run.ledger
        .save_converted(
            run.state,
            entry.kind.ledger_kind(),
            &entry.item.id.to_string(),
            entry.kind.type_name(),
            id,
            fingerprint,
            &c.stamp,
            false,
            mark,
        )
        .await?;
    Ok(c.path)
}

fn place(
    run: &mut Run<'_>,
    paths: &mut HashMap<u64, String>,
    wp_id: u64,
    kind: Kind,
    id: u64,
    path: String,
) {
    paths.insert(wp_id, path.clone());
    run.items.insert(wp_id, Placed { kind, id, path });
}

fn slug_taken(run: &mut Run<'_>, entry: &Entry<'_>, paths: &mut HashMap<u64, String>, why: &str) {
    run.push(
        Level::Error,
        "slug_taken",
        &entry.subject,
        format!("its address is held by content the import did not make; not imported ({why})"),
    );
    run.ledger.count(entry.kind.ledger_kind(), Did::Failed);
    paths.remove(&entry.item.id);
}

fn is_slug_conflict(e: &AdminError) -> bool {
    match e {
        AdminError::Field { field, error } => {
            (field == "slug" || field == "path") && matches!(**error, AdminError::Conflict(_))
        }
        _ => false,
    }
}

/// In a dry run: what already holds the address an entry would be created at (a post
/// with its slug, a page at its path), described, or `None`.
async fn path_holder(
    run: &Run<'_>,
    kind: Kind,
    slug: &str,
    path: Option<&String>,
) -> Result<Option<String>, AdminError> {
    let key = match kind {
        Kind::Post => slug.to_owned(),
        Kind::Page => path.map_or(slug, |p| p.trim_start_matches('/')).to_owned(),
    };
    for (ty, field) in [(POST_TYPE, "slug"), (PAGE_TYPE, "path")] {
        let found = run
            .state
            .store
            .filter(ferropress_core::query::FilterSpec {
                type_name: TypeName::from(ty),
                field: field.to_owned(),
                op: ferropress_core::query::Compare::Eq,
                value: Value::String(key.clone()),
                limit: Some(1),
            })
            .await?;
        if !found.is_empty() {
            return Ok(Some(format!("a {} at /{key}", ty.to_lowercase())));
        }
    }
    Ok(None)
}

/// The stamp of the post or page `id` as it stands: what its import record holds when it
/// was not edited since (tests that set up an earlier release's records need it).
#[cfg(test)]
pub(crate) async fn stamp_for_tests(state: &crate::AppState, kind: Kind, id: u64) -> String {
    write::read_current(state, kind, id)
        .await
        .expect("reads")
        .expect("exists")
        .stamp
}

pub(super) fn tree_json(converted: &Converted) -> serde_json::Value {
    serde_json::to_value(&converted.tree).expect("a block tree serializes")
}
