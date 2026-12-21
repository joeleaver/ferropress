//! A theme's `[listing] excerpt_chars` sets how long a listing row's derived excerpt is, on
//! every listing (the home galley, term archives, date archives). The listing envelopes stay
//! theme-agnostic: they bake the head of each body's text, and the compose step cuts it to the
//! active theme's length, so one cached envelope serves every theme.

use super::terms::{link_term, seed_term};
use super::*;
use crate::content::{EXCERPT_CHARS_DEFAULT, derive_summary};
use crate::{Chrome, Resolved, TaxonomySet, WidgetBoard};

/// 2024-03-15T12:00Z.
const MAR_15: i64 = 1_710_504_000_000;

/// A body long enough that both the default and a 270-character excerpt cut it.
fn long_text() -> String {
    (1..=120)
        .map(|n| format!("word{n}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Write a theme folder `id` under `dir` whose listing prints each row's excerpt between
/// markers, with `listing` appended to its `theme.toml`.
fn write_theme(dir: &Path, id: &str, listing: &str) {
    let theme = dir.join(id);
    std::fs::create_dir_all(&theme).unwrap();
    let manifest = format!("id = \"{id}\"\n{listing}");
    let files = [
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
            "{% extends \"base.html\" %}{% block main %}{% for post in posts %}\
             [[{{ post.excerpt }}]]{% endfor %}{% endblock %}",
        ),
    ];
    for (name, source) in files {
        std::fs::write(theme.join(name), source).unwrap();
    }
}

/// Serve `path` through the real read path (cache hit or miss + rebuild).
async fn serve(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    taxonomies: &TaxonomySet,
    path: &str,
) -> String {
    serve_with(
        store,
        blobs,
        theme,
        taxonomies,
        &SiteSettings::defaults(),
        path,
    )
    .await
}

/// [`serve`] under `settings`.
async fn serve_with(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    taxonomies: &TaxonomySet,
    settings: &SiteSettings,
    path: &str,
) -> String {
    let index = crate::load_content_index(store).await.unwrap();
    match serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &index,
            comment_counts: &crate::CommentCounts::default(),
            taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
        Resolved::Found(html) => html,
        other => panic!("{path}: expected Found, got {other:?}"),
    }
}

/// The excerpts a page printed, in order.
fn excerpts(html: &str) -> Vec<String> {
    html.split("[[")
        .skip(1)
        .map(|s| s.split("]]").next().unwrap().to_owned())
        .collect()
}

/// A published post `slug` dated March 15th 2024 with `text` as its body and `excerpt` as the
/// author's own excerpt.
async fn seed(store: &Arc<dyn RhypeStore>, slug: &str, text: &str, excerpt: &str) -> ObjectId {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000LONG".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }]);
    let id = seed_post_with_block_tree(
        store,
        slug,
        Status::Published,
        tree.to_json_value().unwrap(),
    )
    .await;
    let mut fields = HashMap::new();
    fields.insert("published_at".to_owned(), Value::DateTime(MAR_15));
    fields.insert("excerpt".to_owned(), Value::String(excerpt.to_owned()));
    store
        .update(&TypeName::from(POST_TYPE), id, fields)
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn every_listing_cuts_the_derived_excerpt_at_the_themes_length() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let dir = tmp.path().join("themes");
    write_theme(&dir, "long", "[listing]\nexcerpt_chars = 270\n");
    write_theme(&dir, "plain", "");
    let registry = crate::themes::ThemeRegistry::load_dir(&dir);
    let long = registry.build("long").unwrap();
    let plain = registry.build("plain").unwrap();

    let text = long_text();
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let id = seed(&store, "story", &text, "").await;
    link_term(&store, id, fiction).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let at_270 = derive_summary(&text, 270);
    let at_default = derive_summary(&text, EXCERPT_CHARS_DEFAULT);
    assert_ne!(at_270, at_default);
    let paths = ["/", "/category/fiction", "/2024", "/2024/03", "/2024/03/15"];
    // The first serve of each listing builds and caches its envelope.
    for path in paths {
        let html = serve(&store, &blobs, &long, &taxonomies, path).await;
        assert_eq!(
            excerpts(&html),
            std::slice::from_ref(&at_270),
            "{path} at 270"
        );
    }
    // Change the body behind the cache's back (no regen loop runs here, so nothing evicts):
    // a listing that still shows the old text was served from its cached envelope.
    let mut fields = HashMap::new();
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    store
        .update(&TypeName::from(POST_TYPE), id, fields)
        .await
        .unwrap();
    // Another theme is served those same cached envelopes, cut to its own length: a theme
    // switch rebuilds nothing.
    for path in paths {
        let html = serve(&store, &blobs, &plain, &taxonomies, path).await;
        assert_eq!(
            excerpts(&html),
            std::slice::from_ref(&at_default),
            "{path} at the default, from the cache"
        );
    }
}

#[tokio::test]
async fn the_posts_page_listing_cuts_at_the_themes_length() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let dir = tmp.path().join("themes");
    write_theme(&dir, "long", "[listing]\nexcerpt_chars = 270\n");
    let long = crate::themes::ThemeRegistry::load_dir(&dir)
        .build("long")
        .unwrap();
    let text = long_text();
    seed(&store, "story", &text, "").await;
    let blog = seed_page_with_block_tree(
        &store,
        "blog",
        Status::Published,
        paragraph_block_tree_json(),
    )
    .await;
    let mut settings = SiteSettings::defaults();
    settings.posts_page_id = Some(blog.0);

    let html = serve_with(
        &store,
        &blobs,
        &long,
        &TaxonomySet::default(),
        &settings,
        "/blog",
    )
    .await;
    assert_eq!(excerpts(&html), [derive_summary(&text, 270)], "{html}");
}

#[tokio::test]
async fn an_authors_excerpt_is_shown_whole_whatever_the_themes_length() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let dir = tmp.path().join("themes");
    write_theme(&dir, "short", "[listing]\nexcerpt_chars = 20\n");
    let short = crate::themes::ThemeRegistry::load_dir(&dir)
        .build("short")
        .unwrap();
    let own = "The author's own excerpt, which is longer than twenty characters.";
    seed(&store, "story", &long_text(), own).await;

    let html = serve(&store, &blobs, &short, &TaxonomySet::default(), "/").await;
    assert_eq!(excerpts(&html), [own.replace('\'', "&#x27;")]);
}

#[tokio::test]
async fn a_listing_envelope_with_a_baked_excerpt_is_rebuilt() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let dir = tmp.path().join("themes");
    write_theme(&dir, "long", "[listing]\nexcerpt_chars = 270\n");
    let long = crate::themes::ThemeRegistry::load_dir(&dir)
        .build("long")
        .unwrap();
    let text = long_text();
    seed(&store, "story", &text, "").await;
    // The galley as the previous format wrote it: the excerpt baked at the fixed length.
    let mut legacy = serde_json::to_value(crate::content::CachedFront::Galley {
        rows: vec![crate::content::CachedHomePost {
            id: 1,
            title: "Legacy".to_owned(),
            url: "/story".to_owned(),
            own_excerpt: String::new(),
            summary_head: String::new(),
            body: String::new(),
            lead: String::new(),
            has_more: false,
            more_text: None,
            body_format: crate::content::BODY_FORMAT,
            published_at: None,
            author_id: None,
            term_ids: Vec::new(),
            featured: None,
            comments_open: true,
        }],
        total: 1,
        page: 1,
    })
    .unwrap();
    let row = legacy["Galley"]["rows"][0].as_object_mut().unwrap();
    row.remove("own_excerpt").unwrap();
    row.remove("summary_head").unwrap();
    row.insert("excerpt".to_owned(), "Legacy excerpt".into());
    blobs
        .put(&cache_key("/"), serde_json::to_vec(&legacy).unwrap())
        .await
        .unwrap();

    let html = serve(&store, &blobs, &long, &TaxonomySet::default(), "/").await;
    assert_eq!(
        excerpts(&html),
        [derive_summary(&text, 270)],
        "the old envelope is a miss, rebuilt from the store: {html}"
    );
}

#[test]
fn a_theme_with_an_out_of_range_excerpt_length_does_not_load() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "tiny", "[listing]\nexcerpt_chars = 5\n");
    write_theme(tmp.path(), "typo", "[listing]\nexcerpt_length = 270\n");
    let registry = crate::themes::ThemeRegistry::load_dir(tmp.path());
    assert!(!registry.is_registered("tiny"));
    assert!(!registry.is_registered("typo"));
    let err = crate::themes::check_theme_folder(&tmp.path().join("tiny")).unwrap_err();
    assert!(
        err.contains("[listing] excerpt_chars must be between 20 and 1000, got 5"),
        "{err}"
    );
}

#[tokio::test]
async fn a_pictures_words_stay_out_of_the_excerpt_and_the_description() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, builtin) = boot(tmp.path());
    let dir = tmp.path().join("themes");
    write_theme(&dir, "plain", "");
    let plain = crate::themes::ThemeRegistry::load_dir(&dir)
        .build("plain")
        .unwrap();
    let paragraph = |text: &str| serde_json::json!({"uid": text, "kind": {"type": "paragraph", "runs": [{"text": text}]}});
    let body = serde_json::json!({"schema_version": 1, "blocks": [
        paragraph("We dug."),
        {"uid": "i", "kind": {"type": "image", "media": "m", "alt": "a wheelbarrow",
            "caption": [{"text": "By the greenhouse"}]}},
        paragraph("Then it rained."),
    ]});
    seed_post_with_block_tree(&store, "dug", Status::Published, body).await;

    let none = TaxonomySet::default();
    let html = serve(&store, &blobs, &plain, &none, "/").await;
    assert_eq!(excerpts(&html), ["We dug. Then it rained."]);
    let html = serve(&store, &blobs, &builtin, &none, "/dug").await;
    assert!(
        html.contains("<meta name=\"description\" content=\"We dug. Then it rained.\">"),
        "{html}"
    );
}
