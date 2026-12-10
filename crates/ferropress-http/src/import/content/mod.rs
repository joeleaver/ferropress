//! Posts and pages. Links between them need each one's new path before any is written,
//! so every path is worked out first (the slug; a page's under its parent's), each body
//! is converted against them, and the entries are written parents first. An entry
//! whose path turned out different (a slug taken, an entry that failed) leaves the
//! bodies that link to it converted against the wrong path: those are converted
//! again and saved.

mod source;
mod write;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use ferropress_core::value::{TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_import::content::{self as convert, Context, Converted, Resolve, plain_text};
use ferropress_import::report::{Issue, Level};

use super::ledger::{Did, Plan};
use super::media::MediaRef;
use super::terms::taxonomy_of;
use super::{Run, decode_slug, describe, is_fatal};
use crate::admin::AdminError;
use crate::admin::publish_date::site_zone;
use source::Entry;
pub(super) use source::{Kind, wall_clock};
use write::Request;

/// The longest excerpt Ferropress keeps, in characters.
const EXCERPT_MAX_CHARS: usize = 1000;

/// What an imported post or page became.
#[derive(Debug, Clone)]
pub(super) struct Placed {
    pub kind: Kind,
    pub id: u64,
    /// Its path on the new site (`/hello-world`, `/about/team`).
    pub path: String,
}

/// Rewrites old-site links against the paths and media known so far, remembering
/// which entries it was asked about and what it answered.
struct Resolver<'r> {
    media: &'r HashMap<u64, MediaRef>,
    paths: &'r HashMap<u64, String>,
    asked: RefCell<BTreeMap<u64, Option<String>>>,
}

impl Resolve for Resolver<'_> {
    fn media(&self, attachment: u64) -> Option<String> {
        self.media.get(&attachment).map(|m| m.token.clone())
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
}

/// A conversion and the entry paths it used.
struct Conversion {
    converted: Converted,
    asked: BTreeMap<u64, Option<String>>,
}

fn convert_entry(run: &Run<'_>, entry: &Entry<'_>, paths: &HashMap<u64, String>) -> Conversion {
    let resolver = Resolver {
        media: &run.media,
        paths,
        asked: RefCell::new(BTreeMap::new()),
    };
    let ctx = Context {
        urls: &run.urls,
        resolve: &resolver,
        attachments: &run.attachment_info,
        reusable: &run.reusable,
        item: entry.item.id,
        footnotes: entry.item.meta("footnotes"),
    };
    let converted = convert::convert(&entry.item.content, &ctx);
    Conversion {
        converted,
        asked: resolver.asked.into_inner(),
    }
}

/// An entry this run created or updated: what the fix-up pass needs.
struct Written {
    entry: usize,
    target: u64,
    request: Request,
    asked: BTreeMap<u64, Option<String>>,
    issues: Vec<Issue>,
}

pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let zone = site_zone(run.state);
    let entries = source::select(run, &zone);
    source::report_unread_meta(run, &entries);
    let mut paths = predict_paths(&entries);
    let mut written: Vec<Written> = Vec::new();
    for idx in write_order(&entries) {
        if let Some(w) = import_one(run, &entries[idx], idx, &mut paths).await? {
            written.push(w);
        }
    }
    // Every body converted against a path that turned out different: again.
    for w in &mut written {
        let stale = w
            .asked
            .iter()
            .any(|(id, used)| paths.get(id) != used.as_ref());
        if !stale {
            continue;
        }
        let entry = &entries[w.entry];
        let again = convert_entry(run, entry, &paths);
        w.issues = again.converted.issues.clone();
        if run.ledger.dry_run() {
            continue;
        }
        w.request.tree = tree_json(&again.converted);
        let saved = write::update(run, entry.kind, w.target, w.request.clone()).await;
        match saved {
            Ok(_) => {
                record(run, entry, w.target).await?;
            }
            Err(e) if is_fatal(&e) => return Err(e),
            Err(e) => run.push(
                Level::Warning,
                "links_not_updated",
                &entry.subject,
                format!(
                    "its links to entries whose path changed were not updated: {}",
                    describe(&e)
                ),
            ),
        }
    }
    for w in written {
        let subject = entries[w.entry].subject.clone();
        run.report.extend_issues(&subject, w.issues);
    }
    Ok(())
}

async fn import_one(
    run: &mut Run<'_>,
    entry: &Entry<'_>,
    idx: usize,
    paths: &mut HashMap<u64, String>,
) -> Result<Option<Written>, AdminError> {
    let kind = entry.kind;
    let ledger_kind = kind.ledger_kind();
    let wp_id = entry.item.id;
    let id_key = wp_id.to_string();
    let current = match run.ledger.record(ledger_kind, &id_key) {
        Some(r) => write::current(run, kind, r.target_id).await?,
        None => None,
    };
    let plan = run.ledger.plan(
        &mut run.report,
        &entry.subject,
        ledger_kind,
        &id_key,
        &entry.fingerprint,
        current.as_ref().map(|c| c.stamp.as_str()),
    );
    let target = match plan {
        Plan::Keep { target, adopted } => {
            let c = current.expect("a kept entry exists");
            run.ledger.count(
                ledger_kind,
                if adopted {
                    Did::Adopted
                } else {
                    Did::Unchanged
                },
            );
            place(run, paths, wp_id, kind, target, c.path);
            return Ok(None);
        }
        Plan::Conflict => {
            match current {
                Some(c) => place(
                    run,
                    paths,
                    wp_id,
                    kind,
                    run.ledger
                        .record(ledger_kind, &id_key)
                        .map_or(0, |r| r.target_id),
                    c.path,
                ),
                None => {
                    paths.remove(&wp_id);
                }
            }
            return Ok(None);
        }
        Plan::Update { target } => {
            let c = current.expect("an updated entry exists");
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

    let conversion = convert_entry(run, entry, paths);
    let request = build_request(run, entry, &conversion.converted);
    let issues = conversion.converted.issues.clone();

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
        return Ok(Some(Written {
            entry: idx,
            target: id,
            request,
            asked: conversion.asked,
            issues,
        }));
    }

    let outcome = match target {
        None => write::create(run, kind, request.clone())
            .await
            .map(|(id, _)| (id, Did::Created)),
        Some(t) => write::update(run, kind, t, request.clone())
            .await
            .map(|_| (t, Did::Updated)),
    };
    let (id, did) = match outcome {
        Ok(done) => done,
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => {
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
    let path = record(run, entry, id).await?;
    place(run, paths, wp_id, kind, id, path);
    Ok(Some(Written {
        entry: idx,
        target: id,
        request,
        asked: conversion.asked,
        issues,
    }))
}

/// Save the entry's record from how it now stands; answers its path.
async fn record(run: &mut Run<'_>, entry: &Entry<'_>, id: u64) -> Result<String, AdminError> {
    let c = write::current(run, entry.kind, id)
        .await?
        .ok_or(AdminError::NotFound)?;
    run.ledger
        .save(
            run.state,
            entry.kind.ledger_kind(),
            &entry.item.id.to_string(),
            entry.kind.type_name(),
            id,
            &entry.fingerprint,
            &c.stamp,
            false,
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

/// Everything the write takes besides the body.
fn build_request(run: &mut Run<'_>, entry: &Entry<'_>, converted: &Converted) -> Request {
    let item = entry.item;
    let subject = &entry.subject;
    let author = match run.authors.get(item.creator.trim()) {
        Some(id) => *id,
        None => {
            run.push(
                Level::Warning,
                "author_missing",
                subject,
                format!(
                    "its author {:?} was not imported; it is the importing user's",
                    item.creator
                ),
            );
            run.who.id
        }
    };
    let featured = item
        .meta("_thumbnail_id")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|id| *id != 0)
        .and_then(|att| {
            let found = run.media.get(&att).map(|m| m.id);
            if found.is_none() {
                run.report.push(
                    Level::Warning,
                    "featured_image_missing",
                    subject.clone(),
                    format!("its featured image (attachment {att}) was not imported"),
                );
            }
            found
        });
    let mut terms = Vec::new();
    for t in &item.terms {
        let Some(taxonomy) = taxonomy_of(&t.domain) else {
            continue;
        };
        if entry.kind == Kind::Page {
            run.push(
                Level::Note,
                "page_terms_dropped",
                subject,
                "Ferropress pages have no categories or tags; its terms are not kept",
            );
            break;
        }
        if let Some(id) = run.terms.get(&(taxonomy, decode_slug(&t.slug))) {
            terms.push(*id);
        }
    }
    terms.sort_unstable();
    terms.dedup();
    let parent = if entry.kind == Kind::Page && item.parent != 0 {
        let found = run
            .items
            .get(&item.parent)
            .filter(|p| p.kind == Kind::Page)
            .map(|p| p.id);
        if found.is_none() {
            run.push(
                Level::Warning,
                "page_parent_missing",
                subject,
                format!(
                    "its parent (item {}) is not an imported page; it is a top-level page",
                    item.parent
                ),
            );
        }
        found
    } else {
        None
    };
    let mut excerpt = plain_text(&item.excerpt);
    if excerpt.chars().count() > EXCERPT_MAX_CHARS {
        excerpt = excerpt.chars().take(EXCERPT_MAX_CHARS).collect();
        run.push(
            Level::Warning,
            "excerpt_truncated",
            subject,
            format!("the excerpt is cut to {EXCERPT_MAX_CHARS} characters"),
        );
    }
    Request {
        title: plain_text(&item.title),
        slug: entry.slug.clone(),
        status: entry.status,
        tree: tree_json(converted),
        excerpt,
        featured,
        terms,
        parent,
        menu_order: item.menu_order,
        date: entry.date.clone(),
        author: if run.ledger.dry_run() {
            run.who.id
        } else {
            author
        },
    }
}

fn tree_json(converted: &Converted) -> serde_json::Value {
    serde_json::to_value(&converted.tree).expect("a block tree serializes")
}

/// Every entry's new path as it will be if each is written as asked: `/slug` for a
/// post; a page's under its parent page's.
fn predict_paths(entries: &[Entry<'_>]) -> HashMap<u64, String> {
    let by_id: HashMap<u64, &Entry<'_>> = entries.iter().map(|e| (e.item.id, e)).collect();
    let mut out = HashMap::new();
    for e in entries {
        let mut segments = vec![e.slug.as_str()];
        if e.kind == Kind::Page {
            let mut parent = e.item.parent;
            // Bounded: a cycle in the export can't loop forever.
            for _ in 0..entries.len() {
                match by_id.get(&parent) {
                    Some(p) if p.kind == Kind::Page && parent != 0 => {
                        segments.push(p.slug.as_str());
                        parent = p.item.parent;
                    }
                    _ => break,
                }
            }
        }
        segments.reverse();
        out.insert(e.item.id, format!("/{}", segments.join("/")));
    }
    out
}

/// Posts in export order, then pages parents first.
fn write_order(entries: &[Entry<'_>]) -> Vec<usize> {
    let depth = |e: &Entry<'_>| -> usize {
        let mut d = 0;
        let mut parent = e.item.parent;
        while parent != 0 && d < entries.len() {
            match entries
                .iter()
                .find(|p| p.item.id == parent && p.kind == Kind::Page)
            {
                Some(p) => {
                    d += 1;
                    parent = p.item.parent;
                }
                None => break,
            }
        }
        d
    };
    let mut order: Vec<(usize, usize, usize)> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            (
                usize::from(e.kind == Kind::Page),
                if e.kind == Kind::Page { depth(e) } else { 0 },
                i,
            )
        })
        .collect();
    order.sort();
    order.into_iter().map(|(_, _, i)| i).collect()
}
