//! Old URLs (`docs/import.md`, *Old URLs*): a 301 from each imported post's and page's
//! old permalink path to its new one, from each `_wp_old_slug` path, and from each
//! attachment page to its image. Upload URLs are the media items' aliases (made in the
//! media step); `?p=` links are rewritten in the content.

use std::collections::{BTreeMap, HashMap};

use ferropress_core::role::Capability;
use ferropress_core::{MEDIA_URL_PREFIX, REDIRECT_TYPE};
use ferropress_import::report::{Level, Subject};
use ferropress_import::wxr::Item;

use super::ledger::{Did, Hasher, Plan};
use super::permits::plan_unreadable;
use super::{Run, decode_slug, describe, is_fatal, subject};
use crate::admin::AdminError;
use crate::admin::redirects::RedirectRow;
use crate::admin::redirects::service::{self as redirects, RedirectInput};

const KIND: &str = "redirect";

/// Every redirect an import makes: from the old path to the new one.
struct Wanted {
    from: String,
    to: String,
    subject: Subject,
}

pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let wanted = collect(run);
    if wanted.is_empty() {
        return Ok(());
    }
    if !run.who.role.has(Capability::ManageRedirects) {
        for w in wanted.values() {
            plan_unreadable(
                run,
                KIND,
                &w.from,
                &fingerprint(w),
                REDIRECT_TYPE,
                &w.subject,
                Capability::ManageRedirects,
                "redirecting its old address",
            )
            .await?;
        }
        return Ok(());
    }
    let rows: HashMap<u64, RedirectRow> = redirects::list(run.state, run.who)
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    for w in wanted.values() {
        import_one(run, w, &rows).await?;
    }
    Ok(())
}

/// The redirects to make, by old path (the first claim on a path wins).
fn collect(run: &mut Run<'_>) -> BTreeMap<String, Wanted> {
    let mut out: BTreeMap<String, Wanted> = BTreeMap::new();
    let mut add = |from: String, to: String, subject: &Subject| {
        if from != to && from != "/" && !from.is_empty() {
            out.entry(from.clone()).or_insert(Wanted {
                from,
                to,
                subject: subject.clone(),
            });
        }
    };
    let mut not_redirected = Vec::new();
    for item in &run.export.items {
        match item.post_type.as_str() {
            "post" | "page" => {
                let Some(placed) = run.items.get(&item.id) else {
                    continue;
                };
                let subject = subject(item);
                let Some(old) = old_path(run, item) else {
                    continue;
                };
                add(old.clone(), placed.path.clone(), &subject);
                for old_slug in item.meta_all("_wp_old_slug") {
                    match old_slug_path(&old, &decode_slug(&item.slug), &decode_slug(old_slug)) {
                        Some(from) => add(from, placed.path.clone(), &subject),
                        None => not_redirected.push((subject.clone(), old_slug.to_owned())),
                    }
                }
            }
            "attachment" => {
                let Some(media) = run.media.get(&item.id) else {
                    continue;
                };
                if let Some(old) = old_path(run, item) {
                    add(
                        old,
                        format!("{MEDIA_URL_PREFIX}{}", media.token),
                        &subject(item),
                    );
                }
            }
            _ => {}
        }
    }
    for (subject, slug) in not_redirected {
        run.push(
            Level::Warning,
            "old_slug_not_redirected",
            &subject,
            format!(
                "its old slug {slug:?} has no old path: its permalink does not end in its slug"
            ),
        );
    }
    out
}

/// The path of an item's old permalink on the old site, `None` for a permalink that
/// is only a query (`/?p=123`, `/?page_id=7`), which no redirect can match. Runs of
/// `/` are one, as WordPress reads them (`//greek/x` is `/greek/x`).
fn old_path(run: &Run<'_>, item: &Item) -> Option<String> {
    let local = run.urls.site().local(&item.link)?;
    let path = collapse_slashes(&local.path);
    (path != "/").then_some(path)
}

fn collapse_slashes(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if !(c == '/' && out.ends_with('/')) {
            out.push(c);
        }
    }
    out
}

/// The old permalink path with its last segment, the slug, replaced by an old slug.
fn old_slug_path(path: &str, slug: &str, old_slug: &str) -> Option<String> {
    if old_slug.is_empty() || old_slug == slug || old_slug.contains('/') {
        return None;
    }
    let (head, last) = path.rsplit_once('/')?;
    (last == slug).then(|| format!("{head}/{old_slug}"))
}

fn fingerprint(w: &Wanted) -> String {
    Hasher::new(KIND).str(&w.from).str(&w.to).finish()
}

async fn import_one(
    run: &mut Run<'_>,
    w: &Wanted,
    rows: &HashMap<u64, RedirectRow>,
) -> Result<(), AdminError> {
    let fingerprint = fingerprint(w);
    let current = run
        .ledger
        .record(KIND, &w.from)
        .and_then(|r| rows.get(&r.target_id))
        .map(stamp_of);
    let plan = run.ledger.plan(
        &mut run.report,
        &w.subject,
        KIND,
        &w.from,
        &fingerprint,
        current.as_deref(),
    );
    let input = || RedirectInput {
        from_path: w.from.clone(),
        to_path: w.to.clone(),
        status_code: Some(301),
    };
    let (id, did) = match plan {
        Plan::Keep { adopted, .. } => {
            run.ledger.count(
                KIND,
                if adopted {
                    Did::Adopted
                } else {
                    Did::Unchanged
                },
            );
            return Ok(());
        }
        Plan::Conflict => return Ok(()),
        Plan::Create if run.ledger.dry_run() => (run.placeholder(), Did::Created),
        Plan::Update { target } if run.ledger.dry_run() => (target, Did::Updated),
        Plan::Create => match redirects::create(run.state, run.who, input()).await {
            Ok(row) => (row.id, Did::Created),
            Err(e) => return refused(run, w, e),
        },
        Plan::Update { target } => {
            match redirects::update(run.state, run.who, target, input()).await {
                Ok(row) => (row.id, Did::Updated),
                Err(e) => return refused(run, w, e),
            }
        }
    };
    run.ledger.count(KIND, did);
    let stamp = stamp_of(&RedirectRow {
        id,
        from_path: w.from.clone(),
        to_path: w.to.clone(),
        status_code: 301,
        origin: ferropress_core::redirects::RedirectOrigin::Manual,
    });
    run.ledger
        .save(
            run.state,
            KIND,
            &w.from,
            ferropress_core::REDIRECT_TYPE,
            id,
            &fingerprint,
            &stamp,
            false,
        )
        .await
}

fn refused(run: &mut Run<'_>, w: &Wanted, e: AdminError) -> Result<(), AdminError> {
    if is_fatal(&e) {
        return Err(e);
    }
    run.push(
        Level::Warning,
        "redirect_refused",
        &w.subject,
        format!("no redirect from {} to {}: {}", w.from, w.to, describe(&e)),
    );
    run.ledger.count(KIND, Did::Failed);
    Ok(())
}

/// The stamp of a redirect: where it sends, and how.
fn stamp_of(r: &RedirectRow) -> String {
    Hasher::new(KIND)
        .str(&r.to_path)
        .u64(u64::from(r.status_code))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_of_slashes_are_one() {
        assert_eq!(collapse_slashes("//greek//x"), "/greek/x");
        assert_eq!(collapse_slashes("/a/b"), "/a/b");
    }

    #[test]
    fn an_old_slug_replaces_the_last_segment() {
        assert_eq!(
            old_slug_path("/2024/03/new-name", "new-name", "old-name").as_deref(),
            Some("/2024/03/old-name")
        );
        assert_eq!(old_slug_path("/archives/123", "new-name", "old-name"), None);
        assert_eq!(old_slug_path("/new-name", "new-name", "new-name"), None);
    }
}
