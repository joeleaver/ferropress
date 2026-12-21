//! A page of search results carries what a listing row carries where it applies (`docs/themes.md`,
//! "Search"): the excerpt cut to the theme's `[listing] excerpt_chars`, the byline and its link,
//! a post's terms, the featured image and the comment state; and reading them costs a fixed
//! number of store reads however many results the page lists.

use std::sync::atomic::Ordering;

use super::comment_counts::seed_comment;
use super::counting_store::CountingStore;
use super::terms::{link_term, seed_term};
use super::*;
use crate::content::{EXCERPT_CHARS_DEFAULT, derive_summary};
use crate::search::{Query, Ranked};
use crate::{Chrome, ResultLinks, SearchPage, WidgetBoard, render_search};
use ferropress_core::CommentStatus;

/// The media token the featured image is seeded with.
const MEDIA_UUID: &str = "11111111-2222-4333-8444-555555555555";

/// A body long enough that the default and a 270-character excerpt cut it differently.
fn long_text() -> String {
    (1..=120)
        .map(|n| format!("leek{n}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Seed a published `type_name` entry at `slug` titled `title`, its text `text`, as the admin
/// stores one (the keyword index reads `plaintext` for its words and the body for its excerpt).
async fn seed_entry(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    slug: &str,
    title: &str,
    text: &str,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    if type_name == PAGE_TYPE {
        fields.insert("path".to_owned(), Value::String(slug.to_owned()));
    }
    fields.insert("status".to_owned(), Value::String("published".to_owned()));
    fields.insert("title".to_owned(), Value::String(title.to_owned()));
    fields.insert("plaintext".to_owned(), Value::String(text.to_owned()));
    let body = serde_json::json!({"schema_version": 1, "blocks": [
        {"uid": "p", "kind": {"type": "paragraph", "runs": [{"text": text}]}}
    ]});
    fields.insert("block_tree".to_owned(), Value::Json(body));
    fields.insert("excerpt".to_owned(), Value::String(String::new()));
    fields.insert(
        "published_at".to_owned(),
        Value::DateTime(1_710_504_000_000),
    );
    store
        .create(&TypeName::from(type_name), fields)
        .await
        .expect("seeding an entry must succeed")
}

/// Link `type_name` entry `id`'s to-one `field` to `to`.
async fn link(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
    field: &str,
    to: ObjectId,
) {
    let edge = Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    };
    store
        .link(&edge, to, HashMap::new())
        .await
        .expect("linking must succeed");
}

/// Seed a user with a display name and an author slug.
async fn seed_author(store: &Arc<dyn RhypeStore>, name: &str, slug: &str) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(format!("uuid-{slug}")));
    fields.insert("display_name".to_owned(), Value::String(name.to_owned()));
    fields.insert(
        ferropress_core::author_slug::AUTHOR_SLUG_FIELD.to_owned(),
        Value::String(slug.to_owned()),
    );
    store
        .create(&TypeName::from(USER_TYPE), fields)
        .await
        .expect("seeding a user must succeed")
}

/// Write a theme `id` under `dir` whose `search.html` prints each result's fields between
/// markers, with `listing` appended to its `theme.toml`; without `search_html`, none.
fn write_theme(dir: &Path, id: &str, listing: &str, search_html: bool) {
    let theme = dir.join(id);
    std::fs::create_dir_all(&theme).unwrap();
    let manifest = format!("id = \"{id}\"\n{listing}");
    let mut files = vec![
        ("theme.toml", manifest.as_str()),
        (
            "base.html",
            "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>",
        ),
        (
            "single.html",
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        ),
        (
            "page-wide.html",
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        ),
        (
            "home.html",
            "{% extends \"base.html\" %}{% block main %}{% endblock %}",
        ),
    ];
    if search_html {
        files.push((
            "search.html",
            "{% extends \"base.html\" %}{% block main %}{% for r in search.results %}\
             [[{{ r.kind }}|{{ r.excerpt }}|{{ r.author }}|{{ r.author_url }}|\
             {% for t in r.terms %}{{ t.name }}@{{ t.href }};{% endfor %}|\
             {{ r.featured_image }}|{{ r.comments_open }}|{{ r.comment_count }}]]\
             {% endfor %}{% endblock %}",
        ));
    }
    for (name, source) in files {
        std::fs::write(theme.join(name), source).unwrap();
    }
}

/// The `[[…]]` records a results page printed, each split on `|`, slashes unescaped.
fn records(html: &str) -> Vec<Vec<String>> {
    html.replace("&#x2f;", "/")
        .split("[[")
        .skip(1)
        .map(|s| {
            s.split("]]")
                .next()
                .unwrap()
                .split('|')
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

/// A site's live directories, loaded from its store.
struct Live {
    settings: SiteSettings,
    authors: AuthorDirectory,
    index: crate::ContentIndex,
    taxonomies: crate::TaxonomySet,
    counts: crate::CommentCounts,
    menus: crate::MenuSet,
    widgets: WidgetBoard,
}

impl Live {
    async fn load(store: &Arc<dyn RhypeStore>) -> Self {
        Self {
            settings: SiteSettings::defaults(),
            authors: crate::load_author_directory(store).await.unwrap(),
            index: crate::load_content_index(store).await.unwrap(),
            taxonomies: crate::load_taxonomies(store).await.unwrap(),
            counts: crate::load_comment_counts(store)
                .await
                .unwrap()
                .counts()
                .clone(),
            menus: crate::MenuSet::default(),
            widgets: WidgetBoard::default(),
        }
    }

    fn chrome(&self) -> Chrome<'_> {
        Chrome {
            now: 0,
            settings: &self.settings,
            authors: &self.authors,
            menus: &self.menus,
            index: &self.index,
            comment_counts: &self.counts,
            taxonomies: &self.taxonomies,
            widgets: &self.widgets,
            features: crate::Features::default(),
        }
    }
}

/// Rank `words` on the store's keyword index.
async fn rank(store: &Arc<dyn RhypeStore>, words: &str) -> (Query, Ranked) {
    let handle = crate::SearchIndexHandle::new(crate::load_search_index(store).await.unwrap());
    let query = Query::parse(words);
    let ranked = handle.rank_now(&query);
    (query, ranked)
}

#[tokio::test]
async fn a_result_carries_the_listing_rows_fields_and_the_themes_excerpt_length() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, _blobs, _) = boot(tmp.path());
    let dir = tmp.path().join("themes");
    write_theme(&dir, "long", "[listing]\nexcerpt_chars = 270\n", true);
    write_theme(&dir, "plain", "", true);
    write_theme(&dir, "bare", "[listing]\nexcerpt_chars = 270\n", false);
    let registry = crate::themes::ThemeRegistry::load_dir(&dir);

    let text = long_text();
    let ada = seed_author(&store, "Ada Gardener", "ada").await;
    let post = seed_entry(&store, POST_TYPE, "leeks", "Leeks", &text).await;
    link(&store, POST_TYPE, post, "author", ada).await;
    let veg = seed_term(&store, "category", "veg", "Veg").await;
    link_term(&store, post, veg).await;
    let media = seed_media(&store, MEDIA_UUID).await;
    link(&store, POST_TYPE, post, "featured_media", media).await;
    let page = seed_entry(
        &store,
        PAGE_TYPE,
        "leek-policy",
        "Leek policy",
        "Our leek1 rules.",
    )
    .await;
    link(&store, PAGE_TYPE, page, "author", ada).await;
    let mut closed = HashMap::new();
    closed.insert("comments_open".to_owned(), Value::Bool(false));
    store
        .update(&TypeName::from(PAGE_TYPE), page, closed)
        .await
        .unwrap();

    // Different counts, so neither a constant nor the other kind's count passes.
    for (field, on, n) in [("post", post, 2), ("page", page, 3)] {
        for _ in 0..n {
            seed_comment(&store, field, on, CommentStatus::Approved).await;
        }
    }

    let live = Live::load(&store).await;
    let (query, ranked) = rank(&store, "leek1").await;
    assert_eq!(ranked.hits.len(), 2);
    let links = ResultLinks::read(&store, &live.settings, &ranked, 1)
        .await
        .unwrap();
    let search = SearchPage {
        query: &query,
        ranked: &ranked,
        page: 1,
        links: &links,
    };

    let html = render_search(&registry.build("long").unwrap(), &live.chrome(), search).await;
    let found = records(&html);
    let post_row = found.iter().find(|r| r[0] == "post").expect("the post");
    let page_row = found.iter().find(|r| r[0] == "page").expect("the page");
    assert_eq!(post_row[1], derive_summary(&text, 270));
    assert_eq!(post_row[2], "Ada Gardener");
    assert_eq!(post_row[3], "/author/ada");
    assert_eq!(post_row[4], "Veg@/category/veg;");
    assert_eq!(post_row[5], format!("/media/{MEDIA_UUID}"));
    assert_eq!(post_row[6], "true");
    assert_eq!(post_row[7], "2");
    // A page gets what a page has: its byline and comment state, no terms.
    assert_eq!(page_row[2], "Ada Gardener");
    assert_eq!(page_row[3], "/author/ada");
    assert_eq!(page_row[4], "");
    assert_eq!(page_row[5], "none");
    assert_eq!(page_row[6], "false");
    assert_eq!(page_row[7], "3");

    // A theme that declares no length gets the default, as its listings do.
    let html = render_search(&registry.build("plain").unwrap(), &live.chrome(), search).await;
    let post_row = records(&html).into_iter().find(|r| r[0] == "post").unwrap();
    assert_eq!(post_row[1], derive_summary(&text, EXCERPT_CHARS_DEFAULT));

    // Core's page, for a theme without `search.html`, follows the theme's length too, and
    // shows the byline.
    let html = render_search(&registry.build("bare").unwrap(), &live.chrome(), search).await;
    assert!(html.contains(&derive_summary(&text, 270)), "{html}");
    assert!(html.contains("by Ada Gardener"), "{html}");
}

#[tokio::test]
async fn a_page_of_results_reads_the_store_a_fixed_number_of_times() {
    let tmp = tempfile::tempdir().unwrap();
    let (inner, _blobs, _) = boot(tmp.path());
    let ada = seed_author(&inner, "Ada Gardener", "ada").await;
    let veg = seed_term(&inner, "category", "veg", "Veg").await;
    let media = seed_media(&inner, MEDIA_UUID).await;
    for n in 0..30 {
        let id = seed_entry(&inner, POST_TYPE, &format!("p{n}"), "Leeks", "leeks").await;
        link(&inner, POST_TYPE, id, "author", ada).await;
        link_term(&inner, id, veg).await;
        link(&inner, POST_TYPE, id, "featured_media", media).await;
        let page = seed_entry(&inner, PAGE_TYPE, &format!("g{n}"), "Leeks", "leeks").await;
        link(&inner, PAGE_TYPE, page, "featured_media", media).await;
    }
    let counting = Arc::new(CountingStore {
        inner,
        writes: Default::default(),
        scans: Default::default(),
        id_reads: Default::default(),
    });
    let store: Arc<dyn RhypeStore> = counting.clone();
    let (_, ranked) = rank(&store, "leeks").await;
    assert_eq!(ranked.hits.len(), 60);

    let mut reads_per_page = Vec::new();
    for (posts_per_page, page) in [(2, 1), (10, 1), (50, 1), (50, 2)] {
        let settings = SiteSettings {
            posts_per_page,
            ..SiteSettings::defaults()
        };
        let before = counting.id_reads.load(Ordering::SeqCst);
        let scans = counting.scans.load(Ordering::SeqCst);
        let links = ResultLinks::read(&store, &settings, &ranked, page)
            .await
            .unwrap();
        reads_per_page.push(counting.id_reads.load(Ordering::SeqCst) - before);
        assert_eq!(counting.scans.load(Ordering::SeqCst), scans, "no scan");
        // Every listed result is read, and only those.
        let listed = crate::content::page_hits(&ranked, &settings, page);
        for hit in listed {
            assert!(links.of(hit.key).is_some(), "{:?}", hit.key);
        }
    }
    // Posts' author, terms and image, pages' author and image, and the media: at most six
    // reads, however many results a page lists (fewer when it lists only one kind).
    assert!(reads_per_page.iter().all(|&n| n <= 6), "{reads_per_page:?}");
    // The third lists all fifty of the first: both kinds.
    assert_eq!(reads_per_page[2], 6, "{reads_per_page:?}");
    assert_eq!(counting.writes.load(Ordering::SeqCst), 0);
}
