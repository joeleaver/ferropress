//! Listing rows carry each post's rendered body (`posts[].body`), and the listing context its
//! `total`: what a theme needs to expand the newest posts in full and show the rest as
//! excerpts. The bodies are baked into the listing envelopes, so every change that can change a
//! listed body (a post edit, a plugin-config change for a block a listed post uses) must evict
//! the listings that show it.

use ferropress_core::ports::BlobKey;

use super::terms::{link_term, seed_term};
use super::*;
use crate::{Chrome, Resolved, TaxonomySet, WidgetBoard};

/// A theme whose listing template expands the FIRST row's body in full, shows the rest as
/// excerpts, and prints the listing's `total`: the shape `posts[].body` exists for.
fn expanding_theme(dir: &Path) -> ThemeEngine {
    let theme = dir.join("expander");
    std::fs::create_dir_all(&theme).unwrap();
    let files = [
        ("theme.toml", "id = \"expander\"\nname = \"Expander\"\n"),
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
             {% if loop.index <= 1 %}<div class=\"full\">{{ post.body | safe }}</div>\
             {% else %}<p class=\"excerpt\">{{ post.excerpt }}</p>{% endif %}{% endfor %}\
             <p class=\"total\">{{ total }}</p>{% endblock %}",
        ),
    ];
    for (name, source) in files {
        std::fs::write(theme.join(name), source).unwrap();
    }
    crate::themes::ThemeRegistry::load_dir(dir)
        .build("expander")
        .expect("the expanding theme loads")
}

/// Serve `path` through the real read path (cache hit or miss + rebuild).
async fn serve(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    taxonomies: &TaxonomySet,
    path: &str,
) -> String {
    match serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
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

/// Replace a post's body with one paragraph of `text`, as an editor's save would.
async fn set_body(store: &Arc<dyn RhypeStore>, id: ObjectId, text: &str) {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000EDIT".to_owned(),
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
    let mut fields = HashMap::new();
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(tree.to_json_value().unwrap()),
    );
    store
        .update(&TypeName::from(POST_TYPE), id, fields)
        .await
        .expect("updating the body must succeed");
}

fn engine(store: &Arc<dyn RhypeStore>, blobs: &Arc<dyn BlobStore>) -> ServeEngine {
    ServeEngine::new(
        Arc::clone(store),
        Arc::clone(blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
}

/// The first row's body, as the expanding theme renders it: the post's paragraph, as HTML.
fn expanded(text: &str) -> String {
    format!("<div class=\"full\"><p>{text}</p></div>")
}

#[tokio::test]
async fn home_and_archive_rows_carry_the_rendered_body_and_the_listing_total() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let theme = expanding_theme(&tmp.path().join("themes"));
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    for slug in ["one", "two", "three"] {
        let id = seed_post(&store, slug, Status::Published).await;
        if slug != "three" {
            link_term(&store, id, fiction).await;
        }
    }
    seed_post(&store, "draft", Status::Draft).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let home = serve(&store, &blobs, &theme, &taxonomies, "/").await;
    assert!(
        home.contains(&expanded(PARAGRAPH_TEXT)),
        "the first row's body renders in full, as HTML, not escaped: {home}"
    );
    assert_eq!(
        home.matches("class=\"excerpt\"").count(),
        2,
        "the other rows keep their excerpts: {home}"
    );
    assert!(
        home.contains("<p class=\"total\">3</p>"),
        "`total` counts every published post, never a draft: {home}"
    );

    let archive = serve(&store, &blobs, &theme, &taxonomies, "/category/fiction").await;
    assert!(archive.contains(&expanded(PARAGRAPH_TEXT)), "{archive}");
    assert!(
        archive.contains("<p class=\"total\">2</p>"),
        "on an archive `total` is the term's own count: {archive}"
    );

    // The second request is a cache hit: the body is baked into the envelope.
    assert!(blobs.exists(&cache_key("/")).await.unwrap());
    assert_eq!(serve(&store, &blobs, &theme, &taxonomies, "/").await, home);
}

#[tokio::test]
async fn a_body_edit_regenerates_every_listing_that_shows_the_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let theme = expanding_theme(&tmp.path().join("themes"));
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let id = seed_post(&store, "story", Status::Published).await;
    link_term(&store, id, fiction).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    for path in ["/", "/category/fiction"] {
        let html = serve(&store, &blobs, &theme, &taxonomies, path).await;
        assert!(html.contains(&expanded(PARAGRAPH_TEXT)), "{path}: {html}");
    }

    set_body(&store, id, "A revised body").await;
    engine(&store, &blobs)
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("the post change applies");

    for path in ["/", "/category/fiction"] {
        let html = serve(&store, &blobs, &theme, &taxonomies, path).await;
        assert!(
            html.contains(&expanded("A revised body")) && !html.contains(PARAGRAPH_TEXT),
            "{path} must show the edited body, not the cached one: {html}"
        );
    }
}

/// Warm `/`, home page 2 and a term archive, all listing a post (published or `status`) whose
/// body bakes the `callout` plugin's block. posts_per_page is 10, so 11 more posts make a
/// page 2. Returns the warm keys.
async fn warm_listings_with_a_callout_post(
    tmp: &Path,
    status: Status,
) -> (Arc<dyn RhypeStore>, Arc<dyn BlobStore>, Vec<BlobKey>) {
    let (store, blobs, theme) = boot(tmp);
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let callout =
        seed_post_with_block_tree(&store, "callout", status, custom_block_tree_json("callout"))
            .await;
    link_term(&store, callout, fiction).await;
    for i in 0..11 {
        let id = seed_post(&store, &format!("filler-{i}"), Status::Published).await;
        link_term(&store, id, fiction).await;
    }
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    for path in ["/", "/page/2", "/category/fiction"] {
        serve(&store, &blobs, &theme, &taxonomies, path).await;
    }
    let keys = vec![
        cache_key("/"),
        crate::home_page_cache_key(2),
        crate::archive_cache_key("category/fiction", 1),
    ];
    for key in &keys {
        assert!(blobs.exists(key).await.unwrap(), "{key:?} is warm");
    }
    (store, blobs, keys)
}

#[tokio::test]
async fn a_plugin_config_change_evicts_the_listings_when_a_listed_post_bakes_its_block() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, keys) =
        warm_listings_with_a_callout_post(tmp.path(), Status::Published).await;
    engine(&store, &blobs)
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("the plugin-setting change applies");
    for key in &keys {
        assert!(
            !blobs.exists(key).await.unwrap(),
            "{key:?} bakes the callout post's body, so the plugin's config change must evict it"
        );
    }
}

#[tokio::test]
async fn a_plugin_config_change_keeps_the_listings_when_only_a_draft_bakes_its_block() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, keys) = warm_listings_with_a_callout_post(tmp.path(), Status::Draft).await;
    engine(&store, &blobs)
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("the plugin-setting change applies");
    for key in &keys {
        assert!(
            blobs.exists(key).await.unwrap(),
            "{key:?} lists no post that bakes the plugin, so it stays cached"
        );
    }
}

#[tokio::test]
async fn a_listing_envelope_from_before_bodies_is_rebuilt_not_served_bodiless() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let theme = expanding_theme(&tmp.path().join("themes"));
    seed_post(&store, "story", Status::Published).await;
    // The galley envelope as the previous format wrote it: a row with no `body`.
    let mut legacy = serde_json::to_value(crate::content::CachedFront::Galley {
        rows: vec![crate::content::CachedHomePost {
            id: 1,
            title: "Legacy".to_owned(),
            url: "/story".to_owned(),
            own_excerpt: "Legacy excerpt".to_owned(),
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
    legacy["Galley"]["rows"][0]
        .as_object_mut()
        .expect("a row is an object")
        .remove("body")
        .expect("the current format writes `body`");
    blobs
        .put(&cache_key("/"), serde_json::to_vec(&legacy).unwrap())
        .await
        .unwrap();

    let html = serve(&store, &blobs, &theme, &TaxonomySet::default(), "/").await;
    assert!(
        html.contains(&expanded(PARAGRAPH_TEXT)) && !html.contains("Legacy"),
        "a bodiless legacy envelope is a miss, rebuilt from the store with the body: {html}"
    );
}
