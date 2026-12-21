//! Term archives: claim-only-on-resolve routing and the rollup.

use super::*;
use crate::{Chrome, WidgetBoard};

// ---------------------------------------------------------------------------
// Term archives: claim-only-on-resolve routing + the rollup
// ---------------------------------------------------------------------------

/// Seed one PUBLISHED (or otherwise) post with a distinct title — [`seed_post`]'s title is a
/// fixed "Hello World", which can't distinguish rows in a multi-post archive/rollup assertion.
pub(super) async fn seed_titled_post(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    title: &str,
    status: Status,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String(title.to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding a titled post must succeed")
}

/// A root archive rolls up its OWN direct posts `∪` every descendant's, DEDUPED: a post
/// directly assigned to both the parent and the child appears exactly once.
#[tokio::test]
async fn root_archive_lists_own_and_descendant_posts_deduped() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let space_opera_id = seed_child_term(&store, fiction_id, "space-opera", "Space Opera").await;

    let post_a = seed_titled_post(&store, "post-a", "Post A", Status::Published).await; // fiction only
    let post_b = seed_titled_post(&store, "post-b", "Post B", Status::Published).await; // space-opera only
    let post_c = seed_titled_post(&store, "post-c", "Post C", Status::Published).await; // BOTH — dedup target
    link_term(&store, post_a, fiction_id).await;
    link_term(&store, post_b, space_opera_id).await;
    link_term(&store, post_c, fiction_id).await;
    link_term(&store, post_c, space_opera_id).await;

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    for title in ["Post A", "Post B", "Post C"] {
        assert_eq!(
            html.matches(title).count(),
            1,
            "{title} must appear exactly once (deduped); was:\n{html}"
        );
    }

    let key = crate::archive_cache_key("category/fiction", 1);
    let envelope: crate::content::CachedTermArchive =
        serde_json::from_slice(&blobs.get(&key).await.unwrap()).unwrap();
    assert_eq!(
        envelope.total, 3,
        "the rollup must count all 3 posts, deduped"
    );
}

/// A CHILD archive lists only ITS OWN direct posts — the parent's posts do not leak down.
#[tokio::test]
async fn child_archive_lists_only_its_own_posts() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let space_opera_id = seed_child_term(&store, fiction_id, "space-opera", "Space Opera").await;

    let post_a = seed_titled_post(&store, "post-a", "Post A", Status::Published).await;
    let post_b = seed_titled_post(&store, "post-b", "Post B", Status::Published).await;
    link_term(&store, post_a, fiction_id).await; // fiction ONLY
    link_term(&store, post_b, space_opera_id).await; // space-opera ONLY

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction/space-opera",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    assert!(
        html.contains("Post B"),
        "the child's own post must appear; was:\n{html}"
    );
    assert!(
        !html.contains("Post A"),
        "the PARENT's post must NOT roll DOWN to the child archive; was:\n{html}"
    );
}

/// A draft post linked to a term is excluded from its archive — published-only, same gate
/// [`recent_published_posts`] applies to the home galley/feed.
#[tokio::test]
async fn a_draft_post_is_excluded_from_the_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let published = seed_titled_post(&store, "pub-post", "Published Post", Status::Published).await;
    let draft = seed_titled_post(&store, "draft-post", "Draft Post", Status::Draft).await;
    link_term(&store, published, fiction_id).await;
    link_term(&store, draft, fiction_id).await;

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(html.contains("Published Post"), "was:\n{html}");
    assert!(!html.contains("Draft Post"), "was:\n{html}");

    let key = crate::archive_cache_key("category/fiction", 1);
    let envelope: crate::content::CachedTermArchive =
        serde_json::from_slice(&blobs.get(&key).await.unwrap()).unwrap();
    assert_eq!(envelope.total, 1, "the draft must not count toward total");
}

/// Claim-only-on-resolve: a path shaped like an archive chain that does NOT actually resolve
/// (no such term under that taxonomy key) falls through untouched — a real Page at that path
/// still serves.
#[tokio::test]
async fn an_unresolvable_archive_chain_falls_through_to_the_page() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    // The "category" taxonomy key is live (has a "fiction" term), but "other-team" is not a
    // term under it — so `/category/other-team` cannot resolve as an archive.
    seed_term(&store, "category", "fiction", "Fiction").await;

    let category_page = seed_page(&store, "category", Status::Published, "Category landing.").await;
    let child_page = seed_page(&store, "other-team", Status::Published, "The other team.").await;
    link_parent(&store, child_page, category_page).await;
    crate::backfill_page_paths(&store)
        .await
        .expect("backfill page paths");

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/other-team",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found (the page), got {other:?}"),
    };
    assert!(
        html.contains("The other team."),
        "the page must serve when the chain doesn't resolve as an archive; was:\n{html}"
    );
}

/// When a path DOES resolve as a live archive, it wins even if a Page happens to occupy the
/// identical materialized path (the admin write path's own redirect-guard tests cover
/// PREVENTING this collision; this proves the serve-time PRECEDENCE directly).
#[tokio::test]
async fn the_archive_wins_over_a_page_at_the_same_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;

    let category_page = seed_page(&store, "category", Status::Published, "Category landing.").await;
    let colliding_page = seed_page(
        &store,
        "fiction",
        Status::Published,
        "SHOULD NEVER RENDER — shadowed by the archive.",
    )
    .await;
    link_parent(&store, colliding_page, category_page).await;
    crate::backfill_page_paths(&store)
        .await
        .expect("backfill page paths");

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found (the archive), got {other:?}"),
    };
    assert!(
        !html.contains("SHOULD NEVER RENDER"),
        "the archive must win over a page at the same path; was:\n{html}"
    );
    assert!(
        html.contains("Fiction"),
        "the archive heading must render; was:\n{html}"
    );
}

/// An archive with zero rolled-up posts is a VALID page (the empty-galley shape), not a 404.
#[tokio::test]
async fn an_empty_archive_is_a_valid_page_not_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await; // zero posts linked

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("an empty archive must still be Found, not {other:?}"),
    };
    assert!(
        html.contains("No proofs filed under Fiction yet."),
        "the empty-archive copy must render; was:\n{html}"
    );
}

/// A term's `description` renders in the archive heading when set, and the description
/// paragraph is entirely ABSENT (not an empty tag) when it isn't — a real `serve_path` route
/// for both, since no prior test drove a described term through the live archive branch.
#[tokio::test]
async fn archive_description_renders_when_set_and_is_absent_when_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert(
        "description".to_owned(),
        Value::String("Stories set on a rocky northern coastline.".to_owned()),
    );
    store
        .update(
            &TypeName::from(ferropress_core::TERM_TYPE),
            fiction_id,
            patch,
        )
        .await
        .expect("set the term's description");
    let post = seed_post(&store, SLUG, Status::Published).await;
    link_term(&store, post, fiction_id).await;

    // A term with NO description — the negative case in the same test, both fetched through
    // one `load_taxonomies` reload. A DIFFERENT taxonomy key (`tag`, not `category`) since
    // `seed_term` creates its own Taxonomy row per call — reusing "category" would collide.
    let poetry_id = seed_term(&store, "tag", "poetry", "Poetry").await;
    let post2 = seed_post(&store, "a-poem", Status::Published).await;
    link_term(&store, post2, poetry_id).await;

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let described = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        described.contains(
            "<p class=\"archive-head__desc\">Stories set on a rocky northern coastline.</p>"
        ),
        "a set description must render in its own element; was:\n{described}"
    );

    let undescribed = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/tag/poetry",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    // The bare substring "archive-head__desc" also appears in the shared chrome's OWN CSS (a
    // `.archive-head__desc { ... }` selector), so a whole-document check would be vacuous — the
    // same class of bug the D2 aria_current tests already caught. Check for the actual rendered
    // OPENING TAG instead (CSS never contains `<p class="...">`, only `.archive-head__desc {`).
    assert!(
        !undescribed.contains("<p class=\"archive-head__desc\">"),
        "an empty description must render NO paragraph at all; was:\n{undescribed}"
    );
}

/// The uncached form ([`content::resolve_path`]), a cache MISS build, and a cache HIT must all
/// produce byte-for-byte identical HTML for an archive — mirrors
/// `cached_and_uncached_front_page_are_byte_for_byte_identical`.
#[tokio::test]
async fn cached_and_uncached_archive_are_byte_for_byte_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let user_id = seed_user(&store, "user-ada", "Ada Lovelace").await;
    let post = seed_titled_post(&store, "rich", "Rich Post", Status::Published).await;
    link_term(&store, post, fiction_id).await;
    link_author(&store, post, user_id).await;

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let settings = SiteSettings::defaults();
    let dir = crate::authors::load_author_directory(&store).await.unwrap();
    let path = "/category/fiction";

    let uncached = match content::resolve_path(
        &store,
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir,
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found (uncached), got {other:?}"),
    };
    let miss = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir,
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found (cache miss), got {other:?}"),
    };
    let hit = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir,
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found (cache hit), got {other:?}"),
    };

    // Sanity: the exercised fields actually appear (parity is not vacuously over blanks).
    assert!(hit.contains("Rich Post"), "post rendered: {hit}");
    assert!(hit.contains("Ada Lovelace"), "byline rendered: {hit}");
    assert!(hit.contains("Fiction"), "archive heading rendered: {hit}");

    assert_eq!(
        uncached, miss,
        "resolve_path and serve_path's cache-miss build must match"
    );
    assert_eq!(
        miss, hit,
        "the cache-hit render must equal the cache-miss render"
    );
}

/// A miss write-throughs under the TERM-ARCHIVE cache key ([`archive_cache_key`]) — never the
/// ordinary permalink key, so the two namespaces can never collide.
#[tokio::test]
async fn archive_write_through_uses_the_term_archive_cache_key() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let key = crate::archive_cache_key("category/fiction", 1);
    assert!(
        !blobs.exists(&key).await.unwrap(),
        "cache must be empty before the first serve"
    );

    let _ = serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await;

    assert!(
        blobs.exists(&key).await.unwrap(),
        "a miss must write-through under the term-archive cache key"
    );
    assert!(
        !blobs.exists(&cache_key("/category/fiction")).await.unwrap(),
        "an archive must NOT also populate the ordinary permalink cache key"
    );
    let envelope: crate::content::CachedTermArchive =
        serde_json::from_slice(&blobs.get(&key).await.unwrap()).unwrap();
    assert_eq!(envelope.page, 1);
}

/// F5 (review finding C6, MAJOR): a cache HIT whose envelope's BAKED `term_id` disagrees with
/// the PATH-resolved term id must never be trusted — the blob key is path-derived but the
/// envelope's identity is baked, and the blunt subtree evict that's supposed to keep them in
/// sync is best-effort and racy (a rename/delete+recreate landing between an in-flight
/// request's read and its write-through, or a second instance on a stale snapshot). Hand-write
/// a blob at `/category/fiction`'s cache key whose `term_id` belongs to an entirely different
/// (unrelated) term, and confirm the response renders the PATH's own term's real content — and
/// that the blob is corrected (self-healed) in place, exactly like a format-drifted entry.
#[tokio::test]
async fn archive_hit_with_a_foreign_baked_term_id_is_treated_as_a_miss_and_self_heals() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let post_id =
        seed_titled_post(&store, "the-real-post", "The Real Post", Status::Published).await;
    link_term(&store, post_id, fiction_id).await;
    // An entirely unrelated term (different taxonomy key, so its own path never collides with
    // `/category/fiction`) — this id is what the stale/foreign blob will claim.
    let foreign_id = seed_term(&store, "tag", "unrelated", "Unrelated").await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let key = crate::archive_cache_key("category/fiction", 1);
    let foreign_envelope = crate::content::CachedTermArchive {
        term_id: foreign_id.0,
        rows: vec![],
        total: 0,
        page: 1,
    };
    blobs
        .put(&key, serde_json::to_vec(&foreign_envelope).unwrap())
        .await
        .expect("hand-write the foreign-identity blob");

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        html.contains("Fiction"),
        "the response must render the PATH's own term, not the foreign blob's; was:\n{html}"
    );
    assert!(
        !html.contains("Unrelated"),
        "the foreign term's identity must never leak into the response; was:\n{html}"
    );
    assert!(
        html.contains("The Real Post"),
        "the archive's REAL rollup must render, not the foreign blob's (empty) rows; was:\n{html}"
    );

    let healed: crate::content::CachedTermArchive =
        serde_json::from_slice(&blobs.get(&key).await.unwrap()).unwrap();
    assert_eq!(
        healed.term_id, fiction_id.0,
        "the blob must be corrected in place to the path's own term"
    );
    assert_eq!(
        healed.rows.len(),
        1,
        "the corrected blob carries the real rollup"
    );
}

/// A bare taxonomy key with no chain (`/category`, no term slug) is nobody's canonical
/// archive path — it falls through to the ordinary 404 flow (nothing else claims it either).
#[tokio::test]
async fn a_bare_taxonomy_key_falls_through_to_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("a bare taxonomy key must fall through to 404, got {other:?}"),
    }
}
