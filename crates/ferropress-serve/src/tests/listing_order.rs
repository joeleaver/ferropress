//! Listing order and the pager, with real publish dates.
//!
//! Every listing (the home galley, a term archive, the feed) orders posts newest-first by
//! `published_at`: a back-dated post must sink to where its date puts it, and a post with no
//! publish date sorts last. The other listing tests leave `published_at` unset, so only the
//! id tiebreak ran there. These seed `published_at` explicitly (as an import would) with
//! dates that disagree with creation order, so a listing that ignores the date goes red.

use super::live_site::row_link;
use super::*;

/// The fixture posts in CREATION order (ascending ids): `(slug, title, published_at)`.
/// Titles share no substrings, so a title's position in the HTML is unambiguous.
const POSTS: [(&str, &str, Option<i64>); 5] = [
    ("aster", "Aster", Some(3_000)),
    // Back-dated: created second, but dated before everything else.
    ("birch", "Birch", Some(1_000)),
    ("cedar", "Cedar", Some(2_000)),
    // Never given a publish date: sorts last even though its id is not the lowest.
    ("dogwood", "Dogwood", None),
    // Same instant as Cedar: the deterministic id-DESC tiebreak (only for equal dates)
    // puts it first.
    ("elm", "Elm", Some(2_000)),
];

/// The order every listing must show [`POSTS`] in: newest date first, the same-instant pair
/// by id descending, the undated post last.
const NEWEST_FIRST: [&str; 5] = ["aster", "elm", "cedar", "birch", "dogwood"];

/// Seed [`POSTS`] as published posts; returns their ids in creation order.
async fn seed_dated_posts(store: &Arc<dyn RhypeStore>) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    for (slug, title, published_at) in POSTS {
        let mut fields: HashMap<String, Value> = HashMap::new();
        fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
        fields.insert(
            "status".to_owned(),
            Value::String(Status::Published.as_str().to_owned()),
        );
        fields.insert("title".to_owned(), Value::String(title.to_owned()));
        fields.insert("uuid".to_owned(), Value::String(format!("uuid-{slug}")));
        fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
        fields.insert(
            "block_tree".to_owned(),
            Value::Json(paragraph_block_tree_json()),
        );
        if let Some(at) = published_at {
            fields.insert("published_at".to_owned(), Value::DateTime(at));
        }
        ids.push(
            store
                .create(&TypeName::from(POST_TYPE), fields)
                .await
                .expect("seeding a dated post"),
        );
    }
    ids
}

fn title_of(slug: &str) -> &'static str {
    POSTS
        .iter()
        .find(|(s, _, _)| *s == slug)
        .map(|(_, title, _)| *title)
        .expect("a fixture slug")
}

/// Serve `path` from a cold cache with `posts_per_page`, panicking unless it is found.
async fn listing_html(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    taxonomies: &crate::TaxonomySet,
    posts_per_page: u32,
    path: &str,
) -> String {
    let mut settings = SiteSettings::defaults();
    settings.posts_per_page = posts_per_page;
    match serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &settings,
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        taxonomies,
        path,
    )
    .await
    {
        crate::Resolved::Found(html) => html,
        other => panic!("expected {path} to be served, got {other:?}"),
    }
}

/// The slugs of the listing rows in `html`, in the order they appear. Only fixture slugs are
/// looked for, as the default theme's headline links (`row_link`).
fn row_order(html: &str) -> Vec<&'static str> {
    let mut found: Vec<(usize, &'static str)> = POSTS
        .iter()
        .filter_map(|(slug, title, _)| {
            html.find(&row_link(&format!("/{slug}"), title))
                .map(|at| (at, *slug))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, slug)| slug).collect()
}

/// The pager `<nav>` in `html` with its whitespace collapsed, or `None` when there is none.
fn pager_nav(html: &str) -> Option<String> {
    let start = html.find(r#"<nav class="leaf" aria-label="Pagination""#)?;
    let len = html[start..].find("</nav>").expect("the pager nav closes") + "</nav>".len();
    Some(
        html[start..start + len]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// The pager the default theme renders for a page whose newer/older neighbours are at these
/// hrefs (`None` = the end of the listing in that direction), whitespace-collapsed.
fn expected_pager(newer: Option<&str>, older: Option<&str>) -> String {
    let esc = |href: &str| href.replace('/', "&#x2f;");
    let newer = match newer {
        Some(href) => format!(r#"<a href="{}">&larr; Newer type</a>"#, esc(href)),
        None => r#"<span class="spent">Front of the galley</span>"#.to_owned(),
    };
    let older = match older {
        Some(href) => format!(
            r#"<a href="{}" data-fp-next>Older type &rarr;</a>"#,
            esc(href)
        ),
        None => r#"<span class="spent">End of the galley</span>"#.to_owned(),
    };
    format!(r#"<nav class="leaf" aria-label="Pagination" data-fp-pager> {newer} {older} </nav>"#)
}

/// The home galley lists posts by publish date, not creation order: the back-dated post sinks,
/// the undated post is last, and a same-instant pair breaks by id.
#[tokio::test]
async fn home_lists_posts_by_publish_date_not_creation_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_dated_posts(&store).await;

    let html = listing_html(
        &store,
        &blobs,
        &theme,
        &crate::TaxonomySet::default(),
        10,
        "/",
    )
    .await;
    assert_eq!(row_order(&html), NEWEST_FIRST, "home order in:\n{html}");
    assert_eq!(pager_nav(&html), None, "everything fits on one page");
}

/// A term archive uses the same date order as the home page.
#[tokio::test]
async fn archive_lists_posts_by_publish_date_not_creation_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let news = seed_term(&store, "category", "news", "News").await;
    for id in seed_dated_posts(&store).await {
        link_term(&store, id, news).await;
    }
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let html = listing_html(&store, &blobs, &theme, &taxonomies, 10, "/category/news").await;
    assert_eq!(row_order(&html), NEWEST_FIRST, "archive order in:\n{html}");
}

/// The feed lists the newest `feed_items` posts by publish date: with a window of three, the
/// newest-dated post is in and the back-dated and undated ones are out, whatever their ids.
#[tokio::test]
async fn feed_lists_the_newest_dated_posts() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(tmp.path());
    seed_dated_posts(&store).await;
    let mut settings = SiteSettings::defaults();
    settings.feed_items = 3;

    let feed = crate::feed::build_feed(&store, &NoCustomBlocks, &settings)
        .await
        .expect("build_feed");
    let slugs: Vec<&str> = feed.items.iter().map(|i| i.slug.as_str()).collect();
    assert_eq!(slugs, NEWEST_FIRST[..3]);
    assert_eq!(
        feed.items
            .iter()
            .map(|i| i.published_at)
            .collect::<Vec<_>>(),
        [Some(3_000), Some(2_000), Some(2_000)],
        "each item carries its own publish date"
    );
}

/// Paging two to a page, each page shows the next two posts in date order, and the pager's
/// links are exact: page 1 has no newer link, page 2's newer link is the bare `/` (never
/// `/page/1`), and the last page has no older link.
#[tokio::test]
async fn home_pages_slice_in_date_order_with_exact_pager_links() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_dated_posts(&store).await;
    let taxonomies = crate::TaxonomySet::default();

    let cases = [
        PageCase::new("/", &NEWEST_FIRST[0..2], None, Some("/page/2")),
        PageCase::new("/page/2", &NEWEST_FIRST[2..4], Some("/"), Some("/page/3")),
        PageCase::new("/page/3", &NEWEST_FIRST[4..5], Some("/page/2"), None),
    ];
    for case in cases {
        case.check(&store, &blobs, &theme, &taxonomies).await;
    }
}

/// One listing page's expected rows and pager links.
struct PageCase {
    path: String,
    rows: &'static [&'static str],
    newer: Option<String>,
    older: Option<String>,
}

impl PageCase {
    fn new(
        path: &str,
        rows: &'static [&'static str],
        newer: Option<&str>,
        older: Option<&str>,
    ) -> Self {
        Self {
            path: path.to_owned(),
            rows,
            newer: newer.map(str::to_owned),
            older: older.map(str::to_owned),
        }
    }

    /// Serve the page two posts to a page and check its rows and its exact pager.
    async fn check(
        &self,
        store: &Arc<dyn RhypeStore>,
        blobs: &Arc<dyn BlobStore>,
        theme: &ThemeEngine,
        taxonomies: &crate::TaxonomySet,
    ) {
        let path = &self.path;
        let html = listing_html(store, blobs, theme, taxonomies, 2, path).await;
        assert_eq!(row_order(&html), self.rows, "rows of {path} in:\n{html}");
        assert_eq!(
            pager_nav(&html),
            Some(expected_pager(self.newer.as_deref(), self.older.as_deref())),
            "pager of {path}"
        );
    }
}

/// The archive pager links stay inside the archive: its page 2 links back to the archive's
/// own base, never to `/`.
#[tokio::test]
async fn archive_pages_slice_in_date_order_with_exact_pager_links() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let news = seed_term(&store, "category", "news", "News").await;
    for id in seed_dated_posts(&store).await {
        link_term(&store, id, news).await;
    }
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let base = "/category/news";
    let page = |n: usize| format!("{base}/page/{n}");
    let cases = [
        PageCase::new(base, &NEWEST_FIRST[0..2], None, Some(&page(2))),
        PageCase::new(&page(2), &NEWEST_FIRST[2..4], Some(base), Some(&page(3))),
        PageCase::new(&page(3), &NEWEST_FIRST[4..5], Some(&page(2)), None),
    ];
    for case in cases {
        case.check(&store, &blobs, &theme, &taxonomies).await;
    }
}

/// One post per page (the smallest `posts_per_page` the settings allow): every page holds
/// exactly the next post by date, and each middle page links one step either way.
#[tokio::test]
async fn one_post_per_page_walks_the_whole_listing_in_date_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_dated_posts(&store).await;
    let taxonomies = crate::TaxonomySet::default();
    let href = |n: usize| match n {
        1 => "/".to_owned(),
        n => format!("/page/{n}"),
    };

    for (i, slug) in NEWEST_FIRST.iter().enumerate() {
        let n = i + 1;
        let html = listing_html(&store, &blobs, &theme, &taxonomies, 1, &href(n)).await;
        assert_eq!(
            row_order(&html),
            [*slug],
            "page {n} shows {} in:\n{html}",
            title_of(slug)
        );
        let newer = (n > 1).then(|| href(n - 1));
        let older = (n < NEWEST_FIRST.len()).then(|| href(n + 1));
        assert_eq!(
            pager_nav(&html),
            Some(expected_pager(newer.as_deref(), older.as_deref())),
            "pager of page {n}"
        );
    }
}
