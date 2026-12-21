//! The feeds beside the site feed: each term archive's (`{archive}/feed`) and the site-wide
//! comments feed (`/comments/feed`) — routing, contents, and cache eviction.

use super::*;
use crate::{FeedFormat, FeedRoute};

async fn seed_comment_on(
    store: &Arc<dyn RhypeStore>,
    post: ObjectId,
    name: &str,
    body: &str,
    status: &str,
    created_at: i64,
) -> ObjectId {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert("status".to_owned(), Value::String(status.to_owned()));
    c.insert("body".to_owned(), Value::String(body.to_owned()));
    c.insert("plaintext".to_owned(), Value::String(body.to_owned()));
    c.insert("author_name".to_owned(), Value::String(name.to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(created_at));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment");
    let edge = Edge {
        type_name: TypeName::from(COMMENT_TYPE),
        id,
        field: "post".to_owned(),
    };
    store.link(&edge, post, HashMap::new()).await.unwrap();
    id
}

#[tokio::test]
async fn feed_route_claims_the_comments_feed_and_live_archive_feeds_only() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(tmp.path());
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let opera = seed_child_term(&store, fiction, "space-opera", "Space Opera").await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    assert_eq!(
        crate::feed_route(&taxonomies, "/comments/feed/"),
        Some(FeedRoute::Comments(FeedFormat::Rss))
    );
    assert_eq!(
        crate::feed_route(&taxonomies, "/comments/feed/atom"),
        Some(FeedRoute::Comments(FeedFormat::Atom))
    );
    assert_eq!(
        crate::feed_route(&taxonomies, "/category/fiction/feed/"),
        Some(FeedRoute::Term {
            term_id: fiction.0,
            term_path: "category/fiction".to_owned(),
            format: FeedFormat::Rss,
        })
    );
    assert_eq!(
        crate::feed_route(&taxonomies, "/category/fiction/space-opera/feed/atom"),
        Some(FeedRoute::Term {
            term_id: opera.0,
            term_path: "category/fiction/space-opera".to_owned(),
            format: FeedFormat::Atom,
        })
    );
    for unclaimed in [
        "/category/poetry/feed", // no such term
        "/category/feed",        // the taxonomy base is not an archive
        "/hello-world/feed",     // a post has no feed of its own
        "/category/fiction/feed/rss",
        "/comments",
        "/feed",
    ] {
        assert_eq!(
            crate::feed_route(&taxonomies, unclaimed),
            None,
            "{unclaimed}"
        );
    }
}

#[tokio::test]
async fn a_term_feed_lists_the_archives_rolled_up_posts_under_the_terms_channel() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let opera = seed_child_term(&store, fiction, "space-opera", "Space Opera").await;
    let own = seed_feed_post(&store, "own", "Own Post", "u-own", 1_000).await;
    let child = seed_feed_post(&store, "child", "Child Post", "u-child", 2_000).await;
    seed_feed_post(&store, "elsewhere", "Unfiled Post", "u-else", 3_000).await;
    link_term(&store, own, fiction).await;
    link_term(&store, child, opera).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let mut settings = SiteSettings::defaults();
    settings.title = "Press".to_owned();

    let render = PrerenderCache::new(Arc::clone(&blobs)).begin_render();
    let rss = crate::serve_term_feed(
        &store,
        &render,
        &NoCustomBlocks,
        &settings,
        &AuthorDirectory::default(),
        &crate::ContentIndex::default(),
        &taxonomies,
        fiction.0,
        "category/fiction",
        FeedFormat::Rss,
        Some("https://press.example"),
    )
    .await
    .unwrap();
    assert!(rss.contains("<title>Fiction — Press</title>"), "{rss}");
    assert!(
        rss.contains("<link>https://press.example/category/fiction</link>"),
        "{rss}"
    );
    assert!(
        rss.contains("https://press.example/category/fiction/feed"),
        "the self link: {rss}"
    );
    assert!(
        rss.contains("Own Post") && rss.contains("Child Post"),
        "rolled up"
    );
    assert!(!rss.contains("Unfiled Post"), "only the archive's posts");
    assert!(
        rss.find("Child Post") < rss.find("Own Post"),
        "newest first"
    );

    let atom = crate::serve_term_feed(
        &store,
        &render,
        &NoCustomBlocks,
        &settings,
        &AuthorDirectory::default(),
        &crate::ContentIndex::default(),
        &taxonomies,
        fiction.0,
        "category/fiction",
        FeedFormat::Atom,
        Some("https://press.example"),
    )
    .await
    .unwrap();
    assert!(
        atom.contains("<feed xmlns=\"http://www.w3.org/2005/Atom\""),
        "{atom}"
    );
    assert!(atom.contains("Child Post"));
}

#[tokio::test]
async fn the_comments_feed_lists_approved_comments_on_published_content_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let post = seed_feed_post(&store, "welcome", "Welcome", "u-1", 1_000).await;
    let draft = seed_titled_post(&store, "secret", "Secret", Status::Draft).await;
    seed_comment_on(
        &store,
        post,
        "Ada",
        "First <b>thoughts</b>",
        "approved",
        5_000,
    )
    .await;
    seed_comment_on(&store, post, "Grace", "Second take", "approved", 6_000).await;
    seed_comment_on(&store, post, "Spammer", "Buy now", "pending", 7_000).await;
    seed_comment_on(&store, draft, "Leak", "On a draft", "approved", 8_000).await;
    let index = crate::load_content_index(&store).await.unwrap();

    let render = PrerenderCache::new(Arc::clone(&blobs)).begin_render();
    let serve = |format| {
        let (store, render, index) = (&store, &render, &index);
        async move {
            crate::serve_comments_feed(
                store,
                render,
                index,
                &SiteSettings::defaults(),
                &AuthorDirectory::default(),
                format,
                Some("https://press.example"),
            )
            .await
            .unwrap()
        }
    };
    let rss = serve(FeedFormat::Rss).await;
    assert!(rss.contains("Comment on Welcome by Grace"), "{rss}");
    assert!(rss.contains("Comment on Welcome by Ada"));
    assert!(rss.find("by Grace") < rss.find("by Ada"), "newest first");
    assert!(
        !rss.contains("Spammer"),
        "a pending comment is never syndicated"
    );
    assert!(!rss.contains("Leak"), "nor one on unpublished content");
    assert!(
        rss.contains("https://press.example/welcome#fp-comments"),
        "links to the comments: {rss}"
    );
    assert!(
        rss.contains("First &amp;lt;b&amp;gt;thoughts"),
        "a comment's text is escaped (then escaped again as XML), never markup: {rss}"
    );
    let atom = serve(FeedFormat::Atom).await;
    assert!(atom.contains("<name>Grace</name>"), "{atom}");
    assert!(atom.contains("https://press.example/comments/feed/atom"));
}

#[tokio::test]
async fn a_comment_change_evicts_only_the_comments_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let post = seed_feed_post(&store, "welcome", "Welcome", "u-1", 1_000).await;
    let comment = seed_comment_on(&store, post, "Ada", "Hi", "approved", 5_000).await;
    let index = crate::load_content_index(&store).await.unwrap();
    let render = PrerenderCache::new(Arc::clone(&blobs)).begin_render();
    crate::serve_comments_feed(
        &store,
        &render,
        &index,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        FeedFormat::Rss,
        None,
    )
    .await
    .unwrap();
    crate::serve_feed(
        &store,
        &render,
        &NoCustomBlocks,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        &crate::ContentIndex::default(),
        FeedFormat::Rss,
        None,
    )
    .await
    .unwrap();
    let comments_key = crate::feed::comments_feed_cache_key();
    let site_key = crate::feed::feed_cache_key();
    assert!(blobs.exists(&comments_key).await.unwrap());

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    engine
        .apply_change(&change_of(ChangeKind::Update, COMMENT_TYPE, comment.0, 2))
        .await
        .unwrap();
    assert!(!blobs.exists(&comments_key).await.unwrap(), "evicted");
    assert!(
        blobs.exists(&site_key).await.unwrap(),
        "the post feed stays"
    );
}

#[tokio::test]
async fn a_post_change_evicts_the_term_feeds_and_the_comments_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let post = seed_feed_post(&store, "own", "Own Post", "u-own", 1_000).await;
    link_term(&store, post, fiction).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let index = crate::load_content_index(&store).await.unwrap();
    let render = PrerenderCache::new(Arc::clone(&blobs)).begin_render();
    crate::serve_term_feed(
        &store,
        &render,
        &NoCustomBlocks,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        &crate::ContentIndex::default(),
        &taxonomies,
        fiction.0,
        "category/fiction",
        FeedFormat::Rss,
        None,
    )
    .await
    .unwrap();
    crate::serve_comments_feed(
        &store,
        &render,
        &index,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        FeedFormat::Rss,
        None,
    )
    .await
    .unwrap();
    let term_key = ferropress_core::ports::BlobKey(format!(
        "{}/category/fiction/feed.json",
        crate::TERM_ARCHIVE_CACHE_PREFIX
    ));
    let comments_key = crate::feed::comments_feed_cache_key();
    assert!(
        blobs.exists(&term_key).await.unwrap(),
        "the term feed is cached"
    );

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    engine
        .apply_change(&change(ChangeKind::Update, post))
        .await
        .unwrap();
    assert!(!blobs.exists(&term_key).await.unwrap(), "term feed evicted");
    assert!(
        !blobs.exists(&comments_key).await.unwrap(),
        "a retitled post renames its comments' entries"
    );
}

/// A comment on an untitled post is titled "Comment on (no title) by …", as in WordPress.
#[tokio::test]
async fn a_comment_on_an_untitled_post_names_it_no_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let post = seed_feed_post(&store, "185", "  ", "u-1", 1_000).await;
    seed_comment_on(&store, post, "Ada", "Hi", "approved", 5_000).await;
    let index = crate::load_content_index(&store).await.unwrap();
    let rss = crate::serve_comments_feed(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &index,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        FeedFormat::Rss,
        None,
    )
    .await
    .unwrap();
    assert!(rss.contains("Comment on (no title) by Ada"), "{rss}");
}
