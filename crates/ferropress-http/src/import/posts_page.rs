//! The posts page ([`Options::posts_page`](super::Options::posts_page)): the WordPress
//! page that listed the posts on the old site (its `page_for_posts`), made the site's
//! posts page (`reading.page_for_posts`). A WordPress export does not carry the site's
//! options, so the import is told which page it was, by its path on the old site.
//!
//! It runs at the end of the posts-and-pages step, once every page has its Ferropress
//! id: the page is found in the export by its old path, and what it became by the
//! run's own placement of it (its import record), never by searching the site, so it is
//! always the page this export made. The setting is saved through the Settings service
//! as the importing user, validated exactly as a save on the Settings screen is: the
//! page must be published, and not also the homepage. Anything that keeps it from being
//! set is a finding (`posts_page_not_found`, `posts_page_not_set`), and the rest of the
//! import stands. A re-run sets it again, to the same page.

use serde_json::{Map, Value as JsonValue};

use ferropress_import::report::{Level, Subject};
use ferropress_import::wxr::{Export, Item};

use super::content::Kind;
use super::{Run, decode_slug, describe, is_fatal, subject};
use crate::admin::AdminError;
use crate::admin::settings::service as settings;

const POSTS_PAGE: &str = "reading.page_for_posts";
const FRONT_PAGE: &str = "reading.page_on_front";
const SHOW_ON_FRONT: &str = "reading.show_on_front";

/// A posts page as given (`blog`, `/blog/`, `news/blog`, `caf%C3%A9`) as the path it
/// names: no leading or trailing slash, each segment percent-decoded (`news/blog`).
/// `None` for a blank one, which names none. Refused when it is not a page's path: `/`
/// alone (that is the homepage), an empty segment, or whitespace.
pub fn normalize(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let inner = raw.trim_matches('/');
    if inner.is_empty() {
        return Err(
            "posts_page must name a page by its path on the old site, like blog; / is the homepage"
                .to_owned(),
        );
    }
    let segments: Vec<String> = inner.split('/').map(decode_slug).collect();
    if segments
        .iter()
        .any(|s| s.is_empty() || s.chars().any(char::is_whitespace))
    {
        return Err(format!(
            "posts_page {raw:?} is not a page's path on the old site (like blog or news/blog)"
        ));
    }
    Ok(Some(segments.join("/")))
}

/// Make the page at the old path [`Options::posts_page`](super::Options::posts_page)
/// names the posts page, when one is named. Only the store failing (or the importing
/// user being refused) stops the run; anything else is a finding.
pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let Some(raw) = run.opts.posts_page.as_deref() else {
        return Ok(());
    };
    // One more write, so a cancel that came as the last entry was written leaves it out.
    if run.stopped() {
        return Ok(());
    }
    let path = match normalize(raw) {
        Ok(Some(path)) => path,
        Ok(None) => return Ok(()),
        Err(why) => {
            let label = raw.trim().to_owned();
            run.push(
                Level::Error,
                "posts_page_not_found",
                &Subject::new("page", None, label),
                why,
            );
            return Ok(());
        }
    };
    let Some(item) = page_at(run.export, &path) else {
        run.push(
            Level::Error,
            "posts_page_not_found",
            &Subject::new("page", None, format!("/{path}")),
            format!("no page in the export has the path /{path}; the posts page was not set"),
        );
        return Ok(());
    };
    let subject = subject(item);
    let Some((id, new_path)) = run
        .items
        .get(&item.id)
        .filter(|p| p.kind == Kind::Page)
        .map(|p| (p.id, p.path.clone()))
    else {
        run.push(
            Level::Error,
            "posts_page_not_set",
            &subject,
            format!(
                "the page at /{path} was not imported (see its other findings), so it is not the posts page"
            ),
        );
        return Ok(());
    };

    let values = ferropress_serve::load_values(&run.state.store).await?;
    if run.ledger.dry_run() {
        // Nothing is saved, so what the save would refuse is foretold: the page is
        // written with its export status, and it may not be the homepage too.
        let refusal = if item.status != "publish" || !item.password.is_empty() {
            Some(format!(
                "the posts page must be published; this page is {} in the export",
                export_status(item)
            ))
        } else if values.get(FRONT_PAGE).and_then(JsonValue::as_u64) == Some(id) {
            Some("the posts page and the homepage must be different pages".to_owned())
        } else {
            None
        };
        match refusal {
            Some(why) => not_set(run, &subject, &why),
            None => {
                let msg = format!("would be the posts page, listing the posts at {new_path}");
                set(run, &subject, msg, &values);
            }
        }
        return Ok(());
    }

    let mut change = Map::new();
    change.insert(POSTS_PAGE.to_owned(), JsonValue::from(id));
    match settings::put(run.state, run.who, &change).await {
        Ok(_) => {
            let msg = format!("is the posts page: the posts are listed at {new_path}");
            set(run, &subject, msg, &values);
        }
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => not_set(run, &subject, &describe(&e)),
    }
    Ok(())
}

/// The note that the posts page was (or would be) set, saying when it is not in effect.
fn set(run: &mut Run<'_>, subject: &Subject, mut msg: String, values: &Map<String, JsonValue>) {
    if values.get(SHOW_ON_FRONT).and_then(JsonValue::as_str) != Some("page") {
        msg.push_str(
            "; it takes effect only while the homepage displays a static page \
             (Settings › Reading › Your homepage displays), which it does not now",
        );
    }
    run.push(Level::Note, "posts_page_set", subject, msg);
}

fn not_set(run: &mut Run<'_>, subject: &Subject, why: &str) {
    run.push(
        Level::Error,
        "posts_page_not_set",
        subject,
        format!("not made the posts page: {why}"),
    );
}

/// The item's WordPress status, in Ferropress's words where it has one.
fn export_status(item: &Item) -> &str {
    match item.status.as_str() {
        "publish" => "password-protected",
        "future" => "scheduled",
        "trash" => "in the trash",
        other => other,
    }
}

/// The page whose path on the old site is `path` (normalized): its slug under its
/// parent pages' slugs, as WordPress serves it. Where two pages share it (an export
/// edited by hand, a draft named like a published page), the published one, else the
/// first.
fn page_at<'e>(export: &'e Export, path: &str) -> Option<&'e Item> {
    let pages: Vec<&Item> = export
        .items
        .iter()
        .filter(|i| i.post_type == "page")
        .collect();
    let matching: Vec<&Item> = pages
        .iter()
        .copied()
        .filter(|p| old_path(&pages, p).as_deref() == Some(path))
        .collect();
    matching
        .iter()
        .copied()
        .find(|p| p.status == "publish")
        .or_else(|| matching.first().copied())
}

/// A page's path on the old site, without the leading slash; `None` when a slug on the
/// way is empty (a draft never named). A parent that is not a page of the export puts
/// it at the top level, as the import does; the walk is bounded, so a parent cycle ends.
fn old_path(pages: &[&Item], page: &Item) -> Option<String> {
    let mut segments = vec![slug(page)?];
    let mut parent = page.parent;
    let mut hops = 0;
    while parent != 0 && hops < pages.len() {
        let Some(p) = pages.iter().find(|p| p.id == parent) else {
            break;
        };
        segments.push(slug(p)?);
        parent = p.parent;
        hops += 1;
    }
    segments.reverse();
    Some(segments.join("/"))
}

/// A page's slug as its address had it: decoded, and for a trashed page the slug it had
/// before (WordPress renames it `<slug>__trashed`).
fn slug(item: &Item) -> Option<String> {
    let raw = if item.status == "trash" {
        item.meta("_wp_desired_post_slug")
            .unwrap_or_else(|| item.slug.trim_end_matches("__trashed"))
    } else {
        &item.slug
    };
    let slug = decode_slug(raw);
    (!slug.is_empty()).then_some(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(id: u64, parent: u64, slug: &str, status: &str) -> Item {
        Item {
            id,
            parent,
            slug: slug.to_owned(),
            status: status.to_owned(),
            post_type: "page".to_owned(),
            ..Item::default()
        }
    }

    #[test]
    fn a_posts_page_is_normalized_to_its_path() {
        assert_eq!(normalize("blog"), Ok(Some("blog".to_owned())));
        assert_eq!(normalize(" /blog/ "), Ok(Some("blog".to_owned())));
        assert_eq!(normalize("news/blog/"), Ok(Some("news/blog".to_owned())));
        assert_eq!(normalize("/caf%C3%A9"), Ok(Some("café".to_owned())));
        assert_eq!(normalize("  "), Ok(None));
        assert!(normalize("/").is_err());
        assert!(normalize("news//blog").is_err());
        assert!(normalize("my blog").is_err());
    }

    #[test]
    fn a_page_is_found_by_its_old_path_under_its_parents() {
        let export = Export {
            items: vec![
                page(1, 0, "news", "publish"),
                page(2, 1, "blog", "draft"),
                page(3, 1, "blog", "publish"),
                page(4, 0, "old__trashed", "trash"),
                page(5, 6, "loop", "publish"),
                page(6, 5, "back", "publish"),
            ],
            ..Export::default()
        };
        // The published one of two at one path.
        assert_eq!(page_at(&export, "news/blog").map(|p| p.id), Some(3));
        assert_eq!(page_at(&export, "blog").map(|p| p.id), None);
        assert_eq!(page_at(&export, "news").map(|p| p.id), Some(1));
        assert_eq!(page_at(&export, "old").map(|p| p.id), Some(4));
        // A parent cycle ends.
        assert!(page_at(&export, "loop").is_none());
    }
}
