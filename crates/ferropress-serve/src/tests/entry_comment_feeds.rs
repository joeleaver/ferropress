//! Each post's and page's own comments feed (`<permalink>/feed`, `…/feed/atom`): which paths
//! name one, what it lists, and which changes drop its cached envelope (only its own).

use ferropress_core::ports::BlobKey;

use super::feeds::seed_feed_post;
use super::*;
use crate::FeedFormat;
use crate::comment_counts::Entry;
use crate::feed::entry_comments_feed_cache_key;

/// A comment in `status` on the entry `field` (`post` or `page`) names, at `created_at`.
async fn seed_comment(
    store: &Arc<dyn RhypeStore>,
    field: &str,
    on: ObjectId,
    name: &str,
    status: &str,
    created_at: i64,
) -> ObjectId {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert("status".to_owned(), Value::String(status.to_owned()));
    c.insert(
        "body".to_owned(),
        Value::String(format!("Words from {name}")),
    );
    c.insert(
        "plaintext".to_owned(),
        Value::String(format!("Words from {name}")),
    );
    c.insert("author_name".to_owned(), Value::String(name.to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(created_at));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    c.insert(field.to_owned(), Value::U64(on.0));
    store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment")
}

/// Serve the comments feed of the published entry at `path_key`, through `cache`.
async fn serve(
    store: &Arc<dyn RhypeStore>,
    cache: &PrerenderCache,
    settings: &SiteSettings,
    path_key: &str,
    format: FeedFormat,
) -> String {
    let (entry_type, entry) = crate::resolve_published_entity(store, path_key)
        .await
        .unwrap()
        .expect("a published entry");
    crate::serve_entry_comments_feed(
        store,
        &cache.begin_render(),
        settings,
        &AuthorDirectory::default(),
        entry_type,
        &entry,
        format,
        Some("https://press.example"),
    )
    .await
    .unwrap()
}

#[test]
fn an_entry_feed_path_is_a_path_ending_feed_or_feed_atom() {
    for (path, want) in [
        ("/hello/feed", Some(("hello", FeedFormat::Rss))),
        ("/hello/feed/", Some(("hello", FeedFormat::Rss))),
        ("/hello/feed/atom/", Some(("hello", FeedFormat::Atom))),
        ("/about/team/feed", Some(("about/team", FeedFormat::Rss))),
        ("/feed", None),
        ("/feed/atom", None),
        ("/hello", None),
        ("/hello/feeds", None),
        ("/hello/feed/rss2", None),
    ] {
        assert_eq!(crate::entry_feed_path(path), want, "{path}");
    }
}

#[tokio::test]
async fn a_posts_feed_lists_its_own_approved_comments_newest_first_capped_at_feed_items() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let post = seed_feed_post(&store, "welcome", "Welcome", "u-1", 1_000).await;
    let other = seed_feed_post(&store, "other", "Other", "u-2", 2_000).await;
    seed_comment(&store, "post", post, "Ada", "approved", 5_000).await;
    seed_comment(&store, "post", post, "Grace", "approved", 6_000).await;
    seed_comment(&store, "post", post, "Linus", "approved", 7_000).await;
    seed_comment(&store, "post", post, "Spammer", "pending", 9_000).await;
    seed_comment(&store, "post", other, "Elsewhere", "approved", 8_000).await;
    let mut settings = SiteSettings::defaults();
    settings.feed_items = 2;
    let cache = PrerenderCache::new(Arc::clone(&blobs));

    let rss = serve(&store, &cache, &settings, "welcome", FeedFormat::Rss).await;
    assert!(rss.contains("<title>Comments on: Welcome</title>"), "{rss}");
    assert!(rss.contains("<title>By: Linus</title>"), "{rss}");
    assert!(rss.contains("<title>By: Grace</title>"));
    assert!(
        rss.find("By: Linus") < rss.find("By: Grace"),
        "newest first"
    );
    assert!(!rss.contains("By: Ada"), "capped at feed_items: {rss}");
    assert!(
        !rss.contains("Spammer"),
        "a pending comment is never syndicated"
    );
    assert!(
        !rss.contains("Elsewhere"),
        "another post's comment is not this one's"
    );
    assert!(rss.contains("https://press.example/welcome#fp-comments"));
    assert!(
        rss.contains("https://press.example/welcome/feed"),
        "self link: {rss}"
    );
    assert!(
        rss.contains("tag:ferropress,2020:/comments/feed/atom#comment-"),
        "an item's id is the comment's id in the site comments feed: {rss}"
    );

    let atom = serve(&store, &cache, &settings, "welcome", FeedFormat::Atom).await;
    assert!(atom.contains("<name>Linus</name>"), "{atom}");
    assert!(atom.contains("https://press.example/welcome/feed/atom"));
}

#[tokio::test]
async fn a_page_has_a_comments_feed_and_one_with_none_is_an_empty_valid_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let page = seed_page(&store, "about", Status::Published, "About.").await;
    let mut path: HashMap<String, Value> = HashMap::new();
    path.insert("path".to_owned(), Value::String("about".to_owned()));
    store
        .update(&TypeName::from(PAGE_TYPE), page, path)
        .await
        .unwrap();
    seed_comment(&store, "page", page, "Visitor", "approved", 5_000).await;
    seed_feed_post(&store, "quiet", "Quiet", "u-3", 1_000).await;
    let cache = PrerenderCache::new(Arc::clone(&blobs));
    let settings = SiteSettings::defaults();

    let rss = serve(&store, &cache, &settings, "about", FeedFormat::Rss).await;
    assert!(rss.contains("Comments on: About the Press"), "{rss}");
    assert!(rss.contains("By: Visitor"));
    assert!(rss.contains("https://press.example/about#fp-comments"));

    let quiet = serve(&store, &cache, &settings, "quiet", FeedFormat::Atom).await;
    assert!(quiet.contains("Comments on: Quiet"), "{quiet}");
    assert!(!quiet.contains("<entry>"), "{quiet}");
    assert!(
        quiet.contains("<updated>1970-01-01T00:00:01"),
        "an empty feed was last changed when its entry was: {quiet}"
    );
}

#[tokio::test]
async fn a_cached_feed_takes_the_entrys_new_title_and_address_with_no_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let post = seed_feed_post(&store, "welcome", "Welcome", "u-1", 1_000).await;
    seed_comment(&store, "post", post, "Ada", "approved", 5_000).await;
    let cache = PrerenderCache::new(Arc::clone(&blobs));
    let settings = SiteSettings::defaults();
    serve(&store, &cache, &settings, "welcome", FeedFormat::Rss).await;
    let key = entry_comments_feed_cache_key(Entry::Post(post.0));
    assert!(
        blobs.exists(&key).await.unwrap(),
        "cached under the entry's id"
    );

    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("title".to_owned(), Value::String("Hello again".to_owned()));
    patch.insert("slug".to_owned(), Value::String("hello-again".to_owned()));
    store
        .update(&TypeName::from(POST_TYPE), post, patch)
        .await
        .unwrap();
    let rss = serve(&store, &cache, &settings, "hello-again", FeedFormat::Rss).await;
    assert!(rss.contains("Comments on: Hello again"), "{rss}");
    assert!(rss.contains("https://press.example/hello-again/feed"));
    assert!(rss.contains("By: Ada"), "the cached comments still serve");
}

/// Warm both posts' comments feeds and the site comments feed; the engine and the keys.
async fn warm(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    a: ObjectId,
    b: ObjectId,
) -> (BlobKey, BlobKey) {
    let cache = PrerenderCache::new(Arc::clone(blobs));
    let settings = SiteSettings::defaults();
    serve(store, &cache, &settings, "a", FeedFormat::Rss).await;
    serve(store, &cache, &settings, "b", FeedFormat::Rss).await;
    let (ka, kb) = (
        entry_comments_feed_cache_key(Entry::Post(a.0)),
        entry_comments_feed_cache_key(Entry::Post(b.0)),
    );
    assert!(blobs.exists(&ka).await.unwrap() && blobs.exists(&kb).await.unwrap());
    (ka, kb)
}

fn engine(store: &Arc<dyn RhypeStore>, blobs: &Arc<dyn BlobStore>) -> ServeEngine {
    ServeEngine::new(
        Arc::clone(store),
        Arc::clone(blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
}

fn comment_change(kind: ChangeKind, id: ObjectId, version: u64) -> Change {
    Change {
        version,
        kind,
        type_name: TypeName::from(COMMENT_TYPE),
        object_id: id,
        fields: Some(serde_json::json!({ "status": "approved" })),
        origin: None,
    }
}

#[tokio::test]
async fn a_comment_change_evicts_only_its_own_entrys_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let a = seed_feed_post(&store, "a", "A", "u-a", 1_000).await;
    let b = seed_feed_post(&store, "b", "B", "u-b", 2_000).await;
    let comment = seed_comment(&store, "post", a, "Ada", "pending", 5_000).await;
    let (ka, kb) = warm(&store, &blobs, a, b).await;

    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("status".to_owned(), Value::String("approved".to_owned()));
    store
        .update(&TypeName::from(COMMENT_TYPE), comment, patch)
        .await
        .unwrap();
    engine(&store, &blobs)
        .apply_change(&comment_change(ChangeKind::Update, comment, 2))
        .await
        .unwrap();
    assert!(
        !blobs.exists(&ka).await.unwrap(),
        "its entry's feed is evicted"
    );
    assert!(blobs.exists(&kb).await.unwrap(), "another entry's stays");

    let rss = serve(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)),
        &SiteSettings::defaults(),
        "a",
        FeedFormat::Rss,
    )
    .await;
    assert!(
        rss.contains("By: Ada"),
        "rebuilt with the approved comment: {rss}"
    );
}

#[tokio::test]
async fn a_remembered_comments_delete_evicts_its_entrys_feed_only() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let a = seed_feed_post(&store, "a", "A", "u-a", 1_000).await;
    let b = seed_feed_post(&store, "b", "B", "u-b", 2_000).await;
    let comment = seed_comment(&store, "post", a, "Ada", "approved", 5_000).await;
    let counts = crate::CommentCountsHandle::new(crate::load_comment_counts(&store).await.unwrap());
    let (ka, kb) = warm(&store, &blobs, a, b).await;

    store
        .delete(&TypeName::from(COMMENT_TYPE), comment)
        .await
        .unwrap();
    engine(&store, &blobs)
        .with_comment_counts(counts)
        .apply_change(&comment_change(ChangeKind::Delete, comment, 2))
        .await
        .unwrap();
    assert!(
        !blobs.exists(&ka).await.unwrap(),
        "the deleted comment's entry"
    );
    assert!(blobs.exists(&kb).await.unwrap(), "not another entry's");
}

#[tokio::test]
async fn an_unremembered_comment_delete_evicts_every_entry_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let a = seed_feed_post(&store, "a", "A", "u-a", 1_000).await;
    let b = seed_feed_post(&store, "b", "B", "u-b", 2_000).await;
    let (ka, kb) = warm(&store, &blobs, a, b).await;

    // No counts handle remembers where a deleted comment was: any entry's feed could list it.
    engine(&store, &blobs)
        .apply_change(&comment_change(ChangeKind::Delete, ObjectId(9_999), 2))
        .await
        .unwrap();
    assert!(!blobs.exists(&ka).await.unwrap() && !blobs.exists(&kb).await.unwrap());
}

/// A comment created and deleted while the loop lags: whichever of its two changes the loop
/// reaches, the ledger cannot name its entry, and no feed may go on listing it.
#[tokio::test]
async fn a_lagging_comments_create_evicts_a_feed_built_from_the_store() {
    lagging_comment_leaves_no_feed_listing_it(ChangeKind::Create).await;
}

#[tokio::test]
async fn a_lagging_comments_unknown_delete_evicts_a_feed_built_from_the_store() {
    lagging_comment_leaves_no_feed_listing_it(ChangeKind::Delete).await;
}

async fn lagging_comment_leaves_no_feed_listing_it(kind: ChangeKind) {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let a = seed_feed_post(&store, "a", "A", "u-a", 1_000).await;
    let b = seed_feed_post(&store, "b", "B", "u-b", 2_000).await;
    // The handle was loaded before the comment existed, so it never learns its entry.
    let counts = crate::CommentCountsHandle::new(crate::load_comment_counts(&store).await.unwrap());
    let comment = seed_comment(&store, "post", a, "Ada", "approved", 5_000).await;
    // A request builds `a`'s feed from the store before the loop reaches the create.
    let (ka, _) = warm(&store, &blobs, a, b).await;
    store
        .delete(&TypeName::from(COMMENT_TYPE), comment)
        .await
        .unwrap();

    engine(&store, &blobs)
        .with_comment_counts(counts)
        .apply_change(&comment_change(kind, comment, 2))
        .await
        .unwrap();
    assert!(
        !blobs.exists(&ka).await.unwrap(),
        "the feed listing the deleted comment is gone"
    );
    let rss = serve(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)),
        &SiteSettings::defaults(),
        "a",
        FeedFormat::Rss,
    )
    .await;
    assert!(!rss.contains("By: Ada"), "rebuilt without it: {rss}");
}

#[tokio::test]
async fn an_entry_delete_evicts_its_own_feed_only() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let a = seed_feed_post(&store, "a", "A", "u-a", 1_000).await;
    let b = seed_feed_post(&store, "b", "B", "u-b", 2_000).await;
    let (ka, kb) = warm(&store, &blobs, a, b).await;

    let mut delete = change(ChangeKind::Delete, a);
    delete.version = 2;
    delete.fields = Some(serde_json::json!({ "slug": "a", "status": "published" }));
    engine(&store, &blobs).apply_change(&delete).await.unwrap();
    assert!(
        !blobs.exists(&ka).await.unwrap(),
        "a deleted entry's feed goes"
    );
    assert!(blobs.exists(&kb).await.unwrap(), "no other");
}

#[tokio::test]
async fn feed_items_evicts_every_entry_feed_and_other_settings_none() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let a = seed_feed_post(&store, "a", "A", "u-a", 1_000).await;
    let b = seed_feed_post(&store, "b", "B", "u-b", 2_000).await;
    let (ka, kb) = warm(&store, &blobs, a, b).await;
    let engine = engine(&store, &blobs);

    engine
        .apply_change(&setting_change_with_key(ChangeKind::Update, "site.title"))
        .await
        .unwrap();
    assert!(blobs.exists(&ka).await.unwrap(), "the title composes live");
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.feed_items",
        ))
        .await
        .unwrap();
    assert!(!blobs.exists(&ka).await.unwrap() && !blobs.exists(&kb).await.unwrap());
}
