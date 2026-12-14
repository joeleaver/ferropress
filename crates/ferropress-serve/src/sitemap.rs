//! The XML sitemap (`/sitemap.xml`, sitemaps.org protocol 0.9) as a **cached listing page**.
//!
//! It follows the feed's discipline ([`crate::feed`]): a **content-stable** envelope
//! ([`CachedSitemap`]) is cached once at [`sitemap_cache_key`], and everything that depends on
//! site configuration is composed **live** per request — the absolute URLs (from "Site
//! address"), which page is the front page, and each term archive's href. The regen loop only
//! ever **evicts** the sitemap (on any `Post`, `Page`, `Taxonomy` or `Term` change — see
//! [`ServeEngine`](crate::ServeEngine)); [`serve_sitemap`] is the sole populator.
//!
//! ## What it lists
//!
//! The site root `/`, then every published `Page` (by path), every published `Post` (newest
//! first), and every term archive with at least one published post in its rollup (the archive
//! lists its descendants' posts too, so a parent category with only child-filed posts is
//! non-empty). Each `<lastmod>` is the entry's `updated_at` (else `published_at`); an archive's
//! is its newest member's, and `/`'s is the static front page's own, else the newest post's.
//! The static front page is listed once, at `/` — never again at its own permalink. Paginated
//! listing pages (`/page/2`, …) are not listed: they are reachable from page 1.
//!
//! ## Site address, visibility, size
//!
//! * URLs are absolute against [`resolve_base`]: "Site address" when set, else the request's own
//!   origin (the feed's fallback — a sitemap with relative URLs is invalid), so a fresh site's
//!   sitemap works before the setting is filled in. Set it: a host-derived sitemap follows
//!   whatever host name the crawler used.
//! * With "Search engine visibility" off the sitemap does not exist (`None` → 404), matching
//!   the `Disallow: /` that `robots.txt` then serves.
//! * The protocol caps a sitemap at [`SITEMAP_MAX_URLS`] URLs. Past that, `/sitemap.xml` becomes
//!   a sitemap index over `/sitemap-{n}.xml` parts of that size each.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ferropress_core::error::CoreError;
use ferropress_core::ports::BlobKey;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_render_form::SiteSettings;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;

use crate::cache::RenderTicket;
use crate::content::{is_published, sort_newest_first, str_field};
use crate::datefmt;
use crate::site_url::{abs_url, resolve_base, xml_escape};
use crate::taxonomies::TaxonomySet;
use ferropress_core::encode_path;

/// The most URLs one sitemap file may list (sitemaps.org protocol limit).
pub const SITEMAP_MAX_URLS: usize = 50_000;

/// The `Content-Type` the HTTP handler sets on every sitemap document.
pub const SITEMAP_CONTENT_TYPE: &str = "application/xml; charset=utf-8";

/// Which sitemap document a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SitemapDoc {
    /// `/sitemap.xml`: the whole urlset, or — past [`SITEMAP_MAX_URLS`] — the sitemap index.
    Root,
    /// `/sitemap-{n}.xml`: the `n`th (1-based) part of an indexed sitemap.
    Part(usize),
}

/// The cached sitemap envelope: content-stable rows only (no host, no front-page choice, no
/// archive hrefs — all composed live). `deny_unknown_fields` so a shape change fails to
/// deserialize and self-heals by rebuilding, like every other envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedSitemap {
    /// Pages (path order), then posts (newest first), then non-empty archives (id order).
    pub entries: Vec<SitemapEntry>,
}

/// One cached sitemap row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SitemapEntry {
    pub target: SitemapTarget,
    /// Last-modified instant (epoch millis, UTC), if the content carries one.
    pub lastmod: Option<i64>,
}

/// What a sitemap row points at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum SitemapTarget {
    /// A published post at its root-relative permalink (`/slug`).
    Post { path: String },
    /// A published page at its root-relative permalink (`/parent/child`). Its id identifies
    /// the configured static front page, which is listed at `/` instead.
    Page { id: u64, path: String },
    /// A non-empty term archive. Its href is resolved live from the taxonomy set, so the row
    /// survives nothing a `Term` change would alter (every such change evicts the sitemap).
    Archive { term_id: u64 },
}

/// The reserved prerender-cache key for the sitemap envelope — in the `listing/` namespace no
/// permalink slug can reach (see [`crate::cache_key`]), beside the feed's.
pub(crate) fn sitemap_cache_key() -> BlobKey {
    BlobKey(format!("{}/listing/sitemap.json", crate::CACHE_PREFIX))
}

/// The instant a row was last modified: `updated_at`, else `published_at`.
fn object_lastmod(obj: &Object) -> Option<i64> {
    obj.get("updated_at")
        .and_then(Value::as_datetime)
        .or_else(|| obj.get("published_at").and_then(Value::as_datetime))
}

/// Build the [`CachedSitemap`] from the store: published pages and posts, plus every term archive
/// whose rollup holds a published post. One scan per content type and ONE batched `terms` link
/// read over the published posts — no N+1.
pub(crate) async fn build_sitemap(
    store: &Arc<dyn RhypeStore>,
    taxonomies: &TaxonomySet,
) -> Result<CachedSitemap, CoreError> {
    let mut entries = Vec::new();

    let mut pages: Vec<Object> = store
        .scan(&TypeName::from(PAGE_TYPE))
        .await?
        .into_iter()
        .filter(is_published)
        .collect();
    pages.sort_by_key(|p| str_field(p, "path"));
    for page in &pages {
        let path = str_field(page, "path");
        if path.is_empty() {
            continue; // no materialized permalink yet: nothing to list
        }
        entries.push(SitemapEntry {
            target: SitemapTarget::Page {
                id: page.id.0,
                path: format!("/{path}"),
            },
            lastmod: object_lastmod(page),
        });
    }

    let mut posts: Vec<Object> = store
        .scan(&TypeName::from(POST_TYPE))
        .await?
        .into_iter()
        .filter(is_published)
        .collect();
    sort_newest_first(&mut posts);
    for post in &posts {
        let slug = str_field(post, "slug");
        if slug.is_empty() {
            continue;
        }
        entries.push(SitemapEntry {
            target: SitemapTarget::Post {
                path: format!("/{slug}"),
            },
            lastmod: object_lastmod(post),
        });
    }

    // Term archives: credit each published post's lastmod to every term it is filed under AND
    // every ancestor of those terms (an archive rolls up its descendants' posts).
    let ids: Vec<ObjectId> = posts.iter().map(|p| p.id).collect();
    let term_links = store
        .get_links_many(&TypeName::from(POST_TYPE), &ids, "terms")
        .await?;
    let mut archives: HashMap<u64, Option<i64>> = HashMap::new();
    for (post, terms) in posts.iter().zip(&term_links) {
        let lastmod = object_lastmod(post);
        for term in terms {
            for archive in self_and_ancestors(taxonomies, term.0) {
                let slot = archives.entry(archive).or_insert(None);
                *slot = (*slot).max(lastmod);
            }
        }
    }
    let mut archive_rows: Vec<(u64, Option<i64>)> = archives.into_iter().collect();
    archive_rows.sort_by_key(|(id, _)| *id);
    entries.extend(
        archive_rows
            .into_iter()
            .map(|(term_id, lastmod)| SitemapEntry {
                target: SitemapTarget::Archive { term_id },
                lastmod,
            }),
    );

    Ok(CachedSitemap { entries })
}

/// `term` and each of its ancestors that the taxonomy set knows, nearest first. A term the set
/// does not know (deleted since the link was read) yields nothing; a corrupt parent cycle stops
/// at the first repeat.
fn self_and_ancestors(taxonomies: &TaxonomySet, term: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = Some(term);
    while let Some(id) = cur {
        let Some(entry) = taxonomies.term(id) else {
            break;
        };
        if !seen.insert(id) {
            break;
        }
        out.push(id);
        cur = entry.parent;
    }
    out
}

/// Cache-first resolution of a sitemap document — the static-first hot path, mirroring
/// [`serve_feed`](crate::serve_feed).
///
/// `Ok(None)` when the document does not exist: search-engine visibility is off, or `doc` is a
/// part number the current URL count does not reach (or any part while everything fits in one
/// file). A cache fault degrades to a live build, never an error; the fill is versioned at the
/// ticket's tag so a build a change overtook can never replace the eviction's tombstone.
pub async fn serve_sitemap(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    settings: &SiteSettings,
    taxonomies: &TaxonomySet,
    doc: SitemapDoc,
    request_origin: Option<&str>,
) -> Result<Option<String>, CoreError> {
    if !settings.search_engine_visible {
        return Ok(None);
    }
    let key = sitemap_cache_key();
    let cached = match cache.get(&key).await {
        Ok(bytes) => match serde_json::from_slice::<CachedSitemap>(&bytes) {
            Ok(sitemap) => Some(sitemap),
            Err(e) => {
                tracing::warn!(error = %e, "sitemap cache entry not in the current format; rebuilding");
                None
            }
        },
        Err(CoreError::NotFound { .. }) => None,
        Err(e) => {
            tracing::warn!(error = %e, "sitemap cache read failed; falling back to a live build");
            None
        }
    };
    let sitemap = match cached {
        Some(sitemap) => sitemap,
        None => {
            let built = build_sitemap(store, taxonomies).await?;
            match serde_json::to_vec(&built) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        tracing::warn!(error = %e, "sitemap cache write-through failed; serving uncached build");
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "could not serialize the sitemap envelope; serving uncached build");
                }
            }
            built
        }
    };

    let base = resolve_base(settings, request_origin);
    let urls = sitemap_urls(&sitemap, settings, taxonomies);
    Ok(compose(&urls, doc, &base))
}

/// One composed URL: a root-relative path and its last-modified instant.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SitemapUrl {
    pub path: String,
    pub lastmod: Option<i64>,
}

/// Resolve the envelope against the live settings + taxonomy set: `/` first (its lastmod the
/// static front page's when one is configured and published, else the newest post's), then
/// every row in envelope order — minus the front page's own permalink, and minus an archive the
/// live set can no longer resolve. The posts page (`reading.page_for_posts`) is listed at its
/// own path like any page, but with the newest post's lastmod: its address shows the post
/// listing, not the page's content.
pub(crate) fn sitemap_urls(
    sitemap: &CachedSitemap,
    settings: &SiteSettings,
    taxonomies: &TaxonomySet,
) -> Vec<SitemapUrl> {
    let front_page = settings.front_page_id.and_then(|front| {
        sitemap
            .entries
            .iter()
            .find(|e| matches!(&e.target, SitemapTarget::Page { id, .. } if *id == front))
    });
    let newest_post = sitemap
        .entries
        .iter()
        .filter(|e| matches!(e.target, SitemapTarget::Post { .. }))
        .filter_map(|e| e.lastmod)
        .max();
    let home_lastmod = match front_page {
        Some(page) => page.lastmod,
        None => newest_post,
    };

    // The front page's id, only when that page is actually listed (published): an unpublished
    // or dangling front page means `/` shows the galley, and nothing is dropped below.
    let front_id = front_page.and(settings.front_page_id);

    let mut urls = vec![SitemapUrl {
        path: "/".to_owned(),
        lastmod: home_lastmod,
    }];
    for entry in &sitemap.entries {
        let path = match &entry.target {
            SitemapTarget::Page { id, .. } if Some(*id) == front_id => continue,
            SitemapTarget::Post { path } | SitemapTarget::Page { path, .. } => path.clone(),
            SitemapTarget::Archive { term_id } => match taxonomies.archive_href(*term_id) {
                Some(href) => href,
                None => continue,
            },
        };
        let lastmod = match &entry.target {
            SitemapTarget::Page { id, .. } if Some(*id) == settings.posts_page_id => newest_post,
            _ => entry.lastmod,
        };
        urls.push(SitemapUrl { path, lastmod });
    }
    urls
}

/// The site-relative path of sitemap part `n` (1-based).
pub fn sitemap_part_path(n: usize) -> String {
    format!("/sitemap-{n}.xml")
}

/// Compose `doc` from the resolved URLs, or `None` when it does not exist.
pub(crate) fn compose(urls: &[SitemapUrl], doc: SitemapDoc, base: &str) -> Option<String> {
    let parts = urls.len().div_ceil(SITEMAP_MAX_URLS).max(1);
    match doc {
        SitemapDoc::Root if parts == 1 => Some(compose_urlset(urls, base)),
        SitemapDoc::Root => Some(compose_index(urls, parts, base)),
        SitemapDoc::Part(n) if parts > 1 && (1..=parts).contains(&n) => {
            let start = (n - 1) * SITEMAP_MAX_URLS;
            let end = (start + SITEMAP_MAX_URLS).min(urls.len());
            Some(compose_urlset(&urls[start..end], base))
        }
        SitemapDoc::Part(_) => None,
    }
}

const SITEMAP_NS: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";

/// W3C-datetime (`RFC 3339`) form of an epoch-millis instant, `None` out of range.
fn w3c_datetime(millis: i64) -> Option<String> {
    datefmt::millis_to_utc(millis).format(&Rfc3339).ok()
}

fn push_lastmod(s: &mut String, lastmod: Option<i64>) {
    if let Some(date) = lastmod.and_then(w3c_datetime) {
        s.push_str(&format!("<lastmod>{}</lastmod>", xml_escape(&date)));
    }
}

fn compose_urlset(urls: &[SitemapUrl], base: &str) -> String {
    let mut s = String::with_capacity(128 + urls.len() * 128);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str(&format!("<urlset xmlns=\"{SITEMAP_NS}\">\n"));
    for url in urls {
        let loc = abs_url(base, &encode_path(&url.path));
        s.push_str(&format!("<url><loc>{}</loc>", xml_escape(&loc)));
        push_lastmod(&mut s, url.lastmod);
        s.push_str("</url>\n");
    }
    s.push_str("</urlset>\n");
    s
}

fn compose_index(urls: &[SitemapUrl], parts: usize, base: &str) -> String {
    let mut s = String::with_capacity(128 + parts * 128);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str(&format!("<sitemapindex xmlns=\"{SITEMAP_NS}\">\n"));
    for (i, chunk) in urls.chunks(SITEMAP_MAX_URLS).enumerate() {
        let loc = abs_url(base, &sitemap_part_path(i + 1));
        s.push_str(&format!("<sitemap><loc>{}</loc>", xml_escape(&loc)));
        push_lastmod(&mut s, chunk.iter().filter_map(|u| u.lastmod).max());
        s.push_str("</sitemap>\n");
    }
    s.push_str("</sitemapindex>\n");
    s
}

#[cfg(test)]
mod tests;
