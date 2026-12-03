//! The sitemap as a cached listing: what the store-backed build lists, the read-through fill,
//! and which change events evict it (driven by `apply_change` and by the live regen loop — no
//! sleeps).

use super::live_site::LiveSite;
use super::*;
use crate::sitemap::{CachedSitemap, SitemapTarget, build_sitemap, sitemap_cache_key};
use crate::taxonomies::load_taxonomies;
use crate::{SitemapDoc, serve_sitemap};

const ORIGIN: &str = "https://press.example";

async fn set_fields(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
    fields: Vec<(&str, Value)>,
) {
    let patch = fields
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect::<HashMap<_, _>>();
    store
        .update(&TypeName::from(type_name), id, patch)
        .await
        .expect("store update");
}

/// Serve `/sitemap.xml` through a fresh render ticket with default (visible) settings.
async fn serve_root(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    settings: &SiteSettings,
) -> Option<String> {
    let taxonomies = load_taxonomies(store).await.expect("load taxonomies");
    serve_sitemap(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        settings,
        &taxonomies,
        SitemapDoc::Root,
        Some(ORIGIN),
    )
    .await
    .expect("serve sitemap")
}

#[tokio::test]
async fn the_build_lists_published_content_and_rolled_up_archives_only() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _) = boot(tmp.path());

    let about = seed_page_with_block_tree(
        &store,
        "about",
        Status::Published,
        paragraph_block_tree_json(),
    )
    .await;
    seed_page_with_block_tree(&store, "secret", Status::Draft, paragraph_block_tree_json()).await;
    let post = seed_post(&store, "hello", Status::Published).await;
    set_fields(
        &store,
        POST_TYPE,
        post,
        vec![("updated_at", Value::DateTime(5_000))],
    )
    .await;
    seed_post(&store, "a-draft", Status::Draft).await;

    // `news` holds only a child-filed post; `empty` holds nothing published.
    let news = seed_term(&store, "category", "news", "News").await;
    let local = seed_child_term(&store, news, "local", "Local").await;
    link_term(&store, post, local).await;
    let empty = seed_term(&store, "tag", "empty", "Empty").await;
    let draft = seed_post(&store, "filed-draft", Status::Draft).await;
    link_term(&store, draft, empty).await;

    let taxonomies = load_taxonomies(&store).await.expect("load taxonomies");
    let sitemap = build_sitemap(&store, &taxonomies).await.expect("build");
    let targets: Vec<&SitemapTarget> = sitemap.entries.iter().map(|e| &e.target).collect();
    assert_eq!(
        targets,
        [
            &SitemapTarget::Page {
                id: about.0,
                path: "/about".into()
            },
            &SitemapTarget::Post {
                path: "/hello".into()
            },
            &SitemapTarget::Archive { term_id: news.0 },
            &SitemapTarget::Archive { term_id: local.0 },
        ]
    );
    // An archive's lastmod is its newest member's — the parent included, via the rollup.
    assert!(
        sitemap.entries[1..]
            .iter()
            .all(|e| e.lastmod == Some(5_000))
    );
}

#[tokio::test]
async fn a_read_fills_the_cache_and_a_hidden_site_has_no_sitemap() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    let mut hidden = SiteSettings::defaults();
    hidden.search_engine_visible = false;
    assert_eq!(serve_root(&store, &blobs, &hidden).await, None);
    assert!(
        !blobs.exists(&sitemap_cache_key()).await.unwrap(),
        "a hidden site never builds the sitemap"
    );

    let xml = serve_root(&store, &blobs, &SiteSettings::defaults())
        .await
        .expect("a visible site has a sitemap");
    assert!(xml.contains(&format!("<loc>{ORIGIN}/</loc>")), "{xml}");
    assert!(xml.contains(&format!("<loc>{ORIGIN}/hello</loc>")), "{xml}");
    let bytes = blobs.get(&sitemap_cache_key()).await.expect("filled");
    let cached: CachedSitemap = serde_json::from_slice(&bytes).expect("envelope");
    assert_eq!(cached.entries.len(), 1);

    // "Site address" wins over the request origin, composed live over the same envelope.
    let mut configured = SiteSettings::defaults();
    configured.url = "https://blog.example/".into();
    let xml = serve_root(&store, &blobs, &configured)
        .await
        .expect("sitemap");
    assert!(
        xml.contains("<loc>https://blog.example/hello</loc>"),
        "{xml}"
    );
}

/// Warm the sitemap, returning an engine to drive changes through.
async fn warm(store: &Arc<dyn RhypeStore>, blobs: &Arc<dyn BlobStore>) -> ServeEngine {
    serve_root(store, blobs, &SiteSettings::defaults()).await;
    assert!(blobs.exists(&sitemap_cache_key()).await.unwrap(), "warm");
    ServeEngine::new(
        Arc::clone(store),
        Arc::clone(blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
}

#[tokio::test]
async fn post_page_and_term_changes_evict_the_sitemap_and_settings_do_not() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;
    let page = seed_page_with_block_tree(
        &store,
        "about",
        Status::Published,
        paragraph_block_tree_json(),
    )
    .await;
    let term = seed_term(&store, "category", "news", "News").await;
    let key = sitemap_cache_key();

    let engine = warm(&store, &blobs).await;
    // Every URL in the sitemap is composed live from settings, so no setting evicts it.
    for setting in [
        "site.url",
        "reading.page_on_front",
        "reading.search_engine_visible",
    ] {
        engine
            .apply_change(&setting_change_with_key(ChangeKind::Update, setting))
            .await
            .expect("setting change applies");
        assert!(blobs.exists(&key).await.unwrap(), "{setting} keeps it");
    }

    let changes = [
        change(ChangeKind::Create, post),
        page_change(ChangeKind::Update, page, "about"),
        Change {
            version: 1,
            kind: ChangeKind::Update,
            type_name: TypeName::from(ferropress_core::TERM_TYPE),
            object_id: term,
            fields: None,
            origin: None,
        },
        // A taxonomy change (e.g. a renamed archive base) reshapes every archive row.
        Change {
            version: 1,
            kind: ChangeKind::Update,
            type_name: TypeName::from(ferropress_core::TAXONOMY_TYPE),
            object_id: term,
            fields: None,
            origin: None,
        },
    ];
    for change in changes {
        // A fresh cache per change: the previous change's tombstone (at its commit) would
        // refuse a re-warm from a fresh ticket, exactly as it should.
        let tmp = tempfile::tempdir().expect("tempdir");
        let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(tmp.path().join("blobs")));
        let engine = warm(&store, &blobs).await;
        engine.apply_change(&change).await.expect("change applies");
        assert!(
            !blobs.exists(&key).await.unwrap(),
            "a {} change must evict the sitemap",
            change.type_name.0,
        );
    }
}

/// Through the real change stream: publishing a post evicts the warmed sitemap, and the next
/// read lists it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publishing_a_post_lists_it_on_the_next_read() {
    let mut site = LiveSite::new();
    let post = seed_post(&site.store, "later", Status::Draft).await;
    site.start().await;
    let before = serve_root(&site.store, &site.blobs, &SiteSettings::defaults())
        .await
        .expect("sitemap");
    assert!(
        !before.contains("/later<"),
        "a draft is not listed:\n{before}"
    );

    site.update(
        POST_TYPE,
        post,
        vec![("status", Value::String(Status::Published.as_str().into()))],
    )
    .await;
    site.evicted(&sitemap_cache_key(), "the publish evicts the sitemap")
        .await;
    let after = serve_root(&site.store, &site.blobs, &SiteSettings::defaults())
        .await
        .expect("sitemap");
    assert!(
        after.contains(&format!("<loc>{ORIGIN}/later</loc>")),
        "{after}"
    );
}
