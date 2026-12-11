//! The live regen loop driven off a real change feed: each test serves a page, changes the
//! store the way the admin does, and proves the reader then gets the new page, not the old.

use super::live_site::{LiveSite, paragraph};
use super::*;
use crate::Resolved;
use crate::content::CachedPage;

const SECOND_DRAFT: &str = "The second draft of this body.";

/// Editing a published post's body replaces its cached page: the regen loop writes the new
/// render through, so the next reader gets the new body from the cache, not the old one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edited_body_replaces_the_cached_page() {
    let mut site = LiveSite::new();
    let id = seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    let path = format!("/{SLUG}");
    let key = cache_key(&path);

    // A reader caches the first draft.
    assert!(site.html(&path).await.contains(PARAGRAPH_TEXT));
    let before: CachedPage = site.cached(&key).await.expect("the read cached the page");
    assert!(before.body.contains(PARAGRAPH_TEXT));

    site.update(POST_TYPE, id, vec![("block_tree", paragraph(SECOND_DRAFT))])
        .await;

    // The regen loop rewrites the cached envelope (no reader filled it in between).
    let after: CachedPage = site
        .cached_once(
            &key,
            "the cache holds the second draft",
            |page: &CachedPage| page.body.contains(SECOND_DRAFT),
        )
        .await;
    assert!(
        !after.body.contains(PARAGRAPH_TEXT),
        "the regenerated page still holds the first draft:\n{}",
        after.body
    );
    let html = site.html(&path).await;
    assert!(html.contains(SECOND_DRAFT), "served page:\n{html}");
    assert!(!html.contains(PARAGRAPH_TEXT), "served page:\n{html}");
}

/// Unpublishing a post takes its page down: the regen loop evicts it, so the reader gets a
/// 404 instead of the cached copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unpublishing_a_post_takes_its_cached_page_down() {
    let mut site = LiveSite::new();
    let id = seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    let path = format!("/{SLUG}");

    site.html(&path).await;
    assert!(site.cached::<CachedPage>(&cache_key(&path)).await.is_some());

    site.update(
        POST_TYPE,
        id,
        vec![("status", Value::String(Status::Draft.as_str().to_owned()))],
    )
    .await;

    site.evicted(&cache_key(&path), "the cached page is evicted")
        .await;
    assert!(
        matches!(site.serve(&path).await, Resolved::NotFound),
        "an unpublished post must not be served"
    );
}

/// Deleting a post takes its page down: the engine's Delete event carries the deleted
/// post's slug, and the regen loop evicts its permalink.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_post_takes_its_cached_page_down() {
    let mut site = LiveSite::new();
    let id = seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    let path = format!("/{SLUG}");

    site.html(&path).await;
    assert!(site.cached::<CachedPage>(&cache_key(&path)).await.is_some());

    site.store
        .delete(&TypeName::from(POST_TYPE), id)
        .await
        .expect("delete");

    site.evicted(&cache_key(&path), "the deleted post's page is evicted")
        .await;
    assert!(matches!(site.serve(&path).await, Resolved::NotFound));
}

/// A Delete event that carries no fields still evicts the deleted post's permalink: the
/// live content index remembers where the post was published, and the regen loop evicts
/// that path. Without it the page would stay cached with no event left to evict it.
#[tokio::test]
async fn a_delete_without_a_slug_evicts_the_permalink_the_index_remembers() {
    let mut site = LiveSite::new();
    let id = seed_post(&site.store, SLUG, Status::Published).await;
    // Load the live state (the content index among it) without running the loop, so the
    // test applies the Delete it chooses: one that carries no fields.
    site.load().await;
    let path = format!("/{SLUG}");
    site.html(&path).await;
    assert!(site.cached::<CachedPage>(&cache_key(&path)).await.is_some());

    site.store
        .delete(&TypeName::from(POST_TYPE), id)
        .await
        .expect("delete");
    let mut delete = change_of(ChangeKind::Delete, POST_TYPE, id.0, 100);
    delete.fields = None;
    site.engine
        .apply_change(&delete)
        .await
        .expect("a slug-less delete applies");

    assert!(
        site.cached::<CachedPage>(&cache_key(&path)).await.is_none(),
        "the deleted post's permalink is still cached"
    );
    assert!(matches!(site.serve(&path).await, Resolved::NotFound));
}

/// The PRIMARY Create/Update path reads the slug straight off the change feed (no
/// re-`get`). Proven deterministically: the change references a NON-EXISTENT object
/// id but carries the slug on its `fields`, and a published entity lives at that
/// slug. Reading the slug off the feed renders + caches `/<slug>`; the fallback
/// re-`get` of the missing id would instead error (`NotFound`) and cache nothing —
/// so a written cache entry can ONLY mean the slug came from the feed.
#[tokio::test]
async fn regen_uses_slug_from_change_feed_without_reget() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    // The published entity lives at SLUG (resolved by slug, not by object id).
    seed_post(&store, SLUG, Status::Published).await;

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    let key = cache_key(&format!("/{SLUG}"));
    assert!(!blobs.exists(&key).await.unwrap(), "cache starts empty");

    // Object id 99_999 does not exist — a fallback re-`get` would error. The slug
    // comes off the feed instead, so the page renders and is cached.
    let change = Change {
        version: 1,
        kind: ChangeKind::Update,
        type_name: TypeName::from(POST_TYPE),
        object_id: ObjectId(99_999),
        fields: Some(serde_json::json!({ "slug": SLUG })),
        origin: None,
    };
    engine
        .apply_change(&change)
        .await
        .expect("apply must succeed via the slug-from-feed path (no re-get)");
    assert!(
        blobs.exists(&key).await.unwrap(),
        "slug read off the feed -> /{SLUG} rendered + cached without a re-get"
    );
}

/// Once the regen loop dies, request renders stop filling the cache: nothing is left to
/// apply the next change, so a render cached now could stay stale with no eviction owed.
/// The miss is still rendered and served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_killed_regen_loop_stops_request_renders_filling_the_cache() {
    let mut site = LiveSite::new();
    let id = seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    // Wait until the loop is demonstrably running: it regenerated the post.
    site.update(
        POST_TYPE,
        id,
        vec![("title", Value::String("Running".to_owned()))],
    )
    .await;
    site.cached_once(
        &cache_key(&format!("/{SLUG}")),
        "the loop regenerates the retitled post",
        |page: &CachedPage| page.title == "Running",
    )
    .await;
    assert!(
        site.engine.prerender_cache().begin_render().tag().is_some(),
        "a live loop's renders are tagged"
    );

    site.stop().await;

    // A page the dead loop never saw: a miss.
    seed_post(&site.store, "after-the-loop", Status::Published).await;
    let path = "/after-the-loop";
    site.html(path).await;
    assert!(
        site.cached::<CachedPage>(&cache_key(path)).await.is_none(),
        "a render made after the regen loop died must not be cached"
    );
}
