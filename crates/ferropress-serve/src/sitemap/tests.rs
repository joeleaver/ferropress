//! Pure composition tests: URL resolution against live settings + taxonomies, and the XML
//! documents (urlset vs index, part bounds, well-formedness, encoding, lastmod). Store-backed
//! membership and regen tests live in `crate::tests::sitemap`.

use super::*;
use crate::taxonomies::{TaxonomyInfo, TermEntry};

const NS: &str = "http://www.sitemaps.org/schemas/sitemap/0.9";

fn settings(front_page_id: Option<u64>) -> SiteSettings {
    let mut s = SiteSettings::defaults();
    s.front_page_id = front_page_id;
    s
}

fn taxonomies() -> TaxonomySet {
    TaxonomySet::build(
        [TaxonomyInfo {
            id: 1,
            key: "category".into(),
            label: "Categories".into(),
            hierarchical: true,
        }],
        [(
            10,
            TermEntry {
                taxonomy_key: "category".into(),
                slug: "news".into(),
                name: "News".into(),
                description: String::new(),
                parent: None,
            },
        )],
    )
}

fn entry(target: SitemapTarget, lastmod: Option<i64>) -> SitemapEntry {
    SitemapEntry { target, lastmod }
}

fn sample() -> CachedSitemap {
    CachedSitemap {
        entries: vec![
            entry(
                SitemapTarget::Page {
                    id: 5,
                    path: "/about".into(),
                },
                Some(1_000),
            ),
            entry(
                SitemapTarget::Page {
                    id: 6,
                    path: "/welcome".into(),
                },
                Some(3_000),
            ),
            entry(SitemapTarget::Post { path: "/b".into() }, Some(9_000)),
            entry(SitemapTarget::Post { path: "/a".into() }, Some(2_000)),
            entry(SitemapTarget::Archive { term_id: 10 }, Some(9_000)),
            // A term deleted since the envelope was cached: no live href, skipped.
            entry(SitemapTarget::Archive { term_id: 99 }, Some(9_000)),
        ],
    }
}

fn paths(urls: &[SitemapUrl]) -> Vec<&str> {
    urls.iter().map(|u| u.path.as_str()).collect()
}

#[test]
fn without_a_static_front_page_home_takes_the_newest_post_lastmod() {
    let urls = sitemap_urls(&sample(), &settings(None), &taxonomies());
    assert_eq!(
        paths(&urls),
        ["/", "/about", "/welcome", "/b", "/a", "/category/news"]
    );
    assert_eq!(urls[0].lastmod, Some(9_000));
}

#[test]
fn a_static_front_page_is_listed_once_at_root_with_its_own_lastmod() {
    let urls = sitemap_urls(&sample(), &settings(Some(6)), &taxonomies());
    assert_eq!(paths(&urls), ["/", "/about", "/b", "/a", "/category/news"]);
    assert_eq!(urls[0].lastmod, Some(3_000));
}

#[test]
fn a_front_page_that_is_not_listed_drops_nothing() {
    // An unpublished / dangling front page: `/` is the galley, every page stays listed.
    let urls = sitemap_urls(&sample(), &settings(Some(77)), &taxonomies());
    assert!(paths(&urls).contains(&"/welcome"));
    assert_eq!(urls[0].lastmod, Some(9_000));
}

#[test]
fn the_posts_page_is_listed_at_its_path_with_the_newest_post_lastmod() {
    let mut s = settings(Some(6));
    s.posts_page_id = Some(5);
    let urls = sitemap_urls(&sample(), &s, &taxonomies());
    assert_eq!(paths(&urls), ["/", "/about", "/b", "/a", "/category/news"]);
    assert_eq!(
        urls[0].lastmod,
        Some(3_000),
        "the static front keeps its own"
    );
    assert_eq!(
        urls[1].lastmod,
        Some(9_000),
        "/about lists the posts, so it changes when they do"
    );
}

fn url(path: &str, lastmod: Option<i64>) -> SitemapUrl {
    SitemapUrl {
        path: path.into(),
        lastmod,
    }
}

#[test]
fn a_small_sitemap_is_one_well_formed_urlset_with_encoded_absolute_locs() {
    let urls = [url("/", Some(1_700_000_000_000)), url("/café & co", None)];
    let xml = compose(&urls, SitemapDoc::Root, "https://e.com").expect("root exists");
    let doc = roxmltree::Document::parse(&xml).expect("well-formed");
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "urlset");
    assert_eq!(root.tag_name().namespace(), Some(NS));
    let locs: Vec<&str> = root
        .descendants()
        .filter(|n| n.has_tag_name((NS, "loc")))
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(
        locs,
        ["https://e.com/", "https://e.com/caf%C3%A9%20%26%20co"]
    );
    let lastmods: Vec<&str> = root
        .descendants()
        .filter(|n| n.has_tag_name((NS, "lastmod")))
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(
        lastmods,
        ["2023-11-14T22:13:20Z"],
        "a None lastmod is omitted"
    );
    // No parts exist while everything fits in one file.
    assert_eq!(compose(&urls, SitemapDoc::Part(1), "https://e.com"), None);
}

#[test]
fn past_the_protocol_limit_root_becomes_an_index_over_bounded_parts() {
    let urls: Vec<SitemapUrl> = (0..=SITEMAP_MAX_URLS)
        .map(|i| url(&format!("/p{i}"), Some(i as i64 * 1_000)))
        .collect();
    let index = compose(&urls, SitemapDoc::Root, "https://e.com").expect("index");
    let doc = roxmltree::Document::parse(&index).expect("well-formed index");
    assert_eq!(doc.root_element().tag_name().name(), "sitemapindex");
    let locs: Vec<&str> = doc
        .descendants()
        .filter(|n| n.has_tag_name((NS, "loc")))
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(
        locs,
        ["https://e.com/sitemap-1.xml", "https://e.com/sitemap-2.xml"]
    );

    let first = compose(&urls, SitemapDoc::Part(1), "https://e.com").expect("part 1");
    assert_eq!(first.matches("<url>").count(), SITEMAP_MAX_URLS);
    let second = compose(&urls, SitemapDoc::Part(2), "https://e.com").expect("part 2");
    assert_eq!(second.matches("<url>").count(), 1);
    assert!(second.contains(&format!("https://e.com/p{SITEMAP_MAX_URLS}</loc>")));
    assert_eq!(compose(&urls, SitemapDoc::Part(0), "https://e.com"), None);
    assert_eq!(compose(&urls, SitemapDoc::Part(3), "https://e.com"), None);
}

#[test]
fn self_and_ancestors_stops_on_a_parent_cycle() {
    let term = |parent| TermEntry {
        taxonomy_key: "category".into(),
        slug: "x".into(),
        name: "X".into(),
        description: String::new(),
        parent: Some(parent),
    };
    let set = TaxonomySet::build([], [(1, term(2)), (2, term(1))]);
    assert_eq!(self_and_ancestors(&set, 1), [1, 2]);
    assert!(self_and_ancestors(&set, 3).is_empty());
}
