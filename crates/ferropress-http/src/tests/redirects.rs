//! Moved-URL 301s, archive shadow-guards and the `/page/1` canonical redirect.

use super::*;

/// Seed one `Redirect` row (from_path/to_path, 301), as the admin handler records on a rename.
pub(super) async fn seed_redirect(store: &Arc<dyn RhypeStore>, from: &str, to: &str) {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("from_path".to_owned(), Value::String(from.to_owned()));
    fields.insert("to_path".to_owned(), Value::String(to.to_owned()));
    fields.insert("status_code".to_owned(), Value::U32(301));
    store
        .create(&TypeName::from(REDIRECT_TYPE), fields)
        .await
        .expect("seeding a redirect must succeed");
}

/// Drive one GET and return `(status, Location header)` — for asserting a redirect.
async fn get_redirect(state: &AppState, path: &str) -> (StatusCode, Option<String>) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("request builds");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    (status, location)
}

#[tokio::test]
async fn a_moved_url_301s_to_its_new_home() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    // Record a redirect as the admin handler would after renaming /about -> /company.
    seed_redirect(&store, "/about", "/company").await;
    let redirects = ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    let state = state.with_redirects(redirects);

    // The old path 301s to the new one, BEFORE the cache/resolver is consulted.
    let (status, location) = get_redirect(&state, "/about").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "moved URL must 301");
    assert_eq!(
        location.as_deref(),
        Some("/company"),
        "301 points at the new path"
    );

    // A trailing slash on the old path still forwards (normalized keying).
    let (status, location) = get_redirect(&state, "/about/").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/company"));

    // A path with no redirect falls through to the normal serve path (404 here).
    let (status, _) = get(&state, "/no-such").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a non-redirected path serves normally"
    );
}

/// Seed a Taxonomy row + one Term linked to it (the serve crate's own `seed_term`, mirrored
/// here since this file has no taxonomy fixtures yet). Returns the term's id.
async fn seed_term(
    store: &Arc<dyn RhypeStore>,
    taxonomy_key: &str,
    slug: &str,
    name: &str,
) -> ObjectId {
    let mut t: HashMap<String, Value> = HashMap::new();
    t.insert("key".to_owned(), Value::String(taxonomy_key.to_owned()));
    t.insert("label".to_owned(), Value::String(taxonomy_key.to_owned()));
    t.insert("hierarchical".to_owned(), Value::Bool(true));
    t.insert("multiple".to_owned(), Value::Bool(true));
    t.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let tax_id = store
        .create(&TypeName::from(TAXONOMY_TYPE), t)
        .await
        .expect("seed taxonomy");

    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term_id = store
        .create(&TypeName::from(TERM_TYPE), f)
        .await
        .expect("seed term");
    store
        .link(
            &Edge {
                type_name: TypeName::from(TERM_TYPE),
                id: term_id,
                field: "taxonomy".to_owned(),
            },
            tax_id,
            HashMap::new(),
        )
        .await
        .expect("link term to taxonomy");
    term_id
}

/// The redirect shadow-guard's SERVE-time touch point: a live term archive OWNS a path, so a
/// stale redirect recorded FROM that same path (e.g. before the term existed, or before it was
/// re-slugged onto a once-redirected path) must never fire — the archive always wins.
#[tokio::test]
async fn an_archive_owned_path_wins_over_a_stale_redirect() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());

    seed_term(&store, "category", "fiction", "Fiction").await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    // A stale redirect recorded FROM the path the archive now owns.
    seed_redirect(&store, "/category/fiction", "/somewhere-else").await;
    let redirects = ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    let state = state.with_redirects(redirects);

    let (status, location) = get_redirect(&state, "/category/fiction").await;
    assert_ne!(
        status,
        StatusCode::MOVED_PERMANENTLY,
        "a live archive must win over a stale redirect at the same path"
    );
    assert_eq!(location, None, "no redirect must fire");
    assert_eq!(status, StatusCode::OK, "the archive itself must serve");

    // A path the archive does NOT own still redirects normally (the guard is narrow).
    seed_redirect(&store, "/about", "/company").await;
    let redirects2 = ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    let state = state.with_redirects(redirects2);
    let (status, location) = get_redirect(&state, "/about").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/company"));
}

/// F1 (review findings C1/C4/C7): the redirect shadow-guard must recognize an archive's OWN
/// paginated pages as archive-owned too, not just its bare page-1 path — a stale redirect
/// recorded at `{archive}/page/2` (e.g. from a Page that once lived there, before it was
/// deleted/moved and a term later took the bare path) must never shadow the archive's own
/// second page.
#[tokio::test]
async fn an_archive_owned_page_2_wins_over_a_stale_redirect_at_the_same_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());

    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    // 15 published posts, default posts_per_page = 10 -> a real, live page 2.
    for i in 0..15 {
        let post_id = seed_post(&store, &format!("post-{i}"), Status::Published).await;
        link_term(&store, post_id, fiction_id).await;
    }
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    // A stale redirect recorded FROM the archive's own page-2 path.
    seed_redirect(&store, "/category/fiction/page/2", "/somewhere-else").await;
    let redirects = ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    let state = state.with_redirects(redirects);

    let (status, location) = get_redirect(&state, "/category/fiction/page/2").await;
    assert_ne!(
        status,
        StatusCode::MOVED_PERMANENTLY,
        "a live archive's own page 2 must win over a stale redirect at the same path"
    );
    assert_eq!(location, None, "no redirect must fire");
    assert_eq!(
        status,
        StatusCode::OK,
        "the archive's page 2 itself must serve"
    );

    // A path the archive does NOT own (a different, unrelated page-shaped path) still
    // redirects normally — the widened guard must stay narrow, not swallow every /page/N.
    seed_redirect(&store, "/about/page/2", "/company").await;
    let redirects2 = ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    let state = state.with_redirects(redirects2);
    let (status, location) = get_redirect(&state, "/about/page/2").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/company"));
}

/// A bare structural `/page/1` suffix 301s to the home base (`/`) — page 1's canonical URL
/// has no suffix at all.
#[tokio::test]
async fn bare_page_1_suffix_redirects_to_the_home_base() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    let (status, location) = get_redirect(&state, "/page/1").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/"));
}

/// The archive twin: `/{taxonomy_key}/{chain}/page/1` 301s to the archive's own bare base.
#[tokio::test]
async fn archive_page_1_suffix_redirects_to_the_archive_base() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    let (status, location) = get_redirect(&state, "/category/fiction/page/1").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/category/fiction"));
}

/// F3 (review finding C3): the synthetic `/page/1` 301 is pure canonical-URL normalization of
/// the SAME resource (never a recorded redirect to a DIFFERENT destination), so a query string
/// on the request must be carried across to the Location header — exactly as WordPress's own
/// canonical redirect does. Dropping it would silently lose UTM/campaign tracking params on
/// every page-1 pagination link. Covers both the home base and an archive base.
#[tokio::test]
async fn page_1_suffix_301_carries_the_query_string() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    let (status, location) =
        get_redirect(&state, "/page/1?utm_source=newsletter&utm_campaign=spring").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        location.as_deref(),
        Some("/?utm_source=newsletter&utm_campaign=spring"),
        "the query string must survive the canonical-URL 301"
    );

    let (status, location) = get_redirect(&state, "/category/fiction/page/1?utm_source=x").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/category/fiction?utm_source=x"));

    // No query string at all: unchanged from before (no stray trailing `?`).
    let (status, location) = get_redirect(&state, "/page/1").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/"));

    // A present-but-empty query (`?` alone) carries nothing either.
    let (status, location) = get_redirect(&state, "/page/1?").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/"));
}

/// Claim-only-on-resolve extends to the `/page/1` 301 rule too: a path shaped like a
/// page-1 suffix whose stripped base resolves as NEITHER the front nor a live archive must
/// never redirect (it would 301 to a dead page) — it falls through to the ordinary 404 flow.
#[tokio::test]
async fn page_1_suffix_does_not_redirect_when_the_base_does_not_resolve() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    let (status, location) = get_redirect(&state, "/no-such-archive/page/1").await;
    assert_ne!(
        status,
        StatusCode::MOVED_PERMANENTLY,
        "an unresolvable base must never 301"
    );
    assert_eq!(location, None);
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "falls through to the ordinary 404 flow"
    );
}

/// F2 (review finding C2), the http-layer half: `strip_bare_page_one_suffix` is an EXACT
/// literal match on `"page/1"` — it already correctly rejects non-canonical spellings
/// (`"page/01"`, `"page/+1"`), unlike `ferropress_serve::strip_page_suffix` before its own F2
/// fix. Direct unit coverage for both functions, so a future edit to either can't silently
/// reopen the asymmetry the review caught.
#[test]
fn strip_bare_page_one_suffix_rejects_non_canonical_spellings() {
    assert_eq!(strip_bare_page_one_suffix("page/1"), Some(""));
    assert_eq!(
        strip_bare_page_one_suffix("category/fiction/page/1"),
        Some("category/fiction")
    );
    for path in ["page/01", "page/+1", "page/0000001"] {
        assert_eq!(
            strip_bare_page_one_suffix(path),
            None,
            "{path:?} is a non-canonical spelling of page 1 and must not match"
        );
    }
    // A different (real) page number is never this suffix.
    assert_eq!(strip_bare_page_one_suffix("page/2"), None);
    assert_eq!(
        strip_bare_page_one_suffix("page/18446744073709551615"),
        None
    );
    assert_eq!(strip_bare_page_one_suffix("about"), None);
}

/// F1 (review findings C1/C4/C7), the pure-function half: `path_is_front_or_archive_owned`
/// against a synthetic taxonomy — no store, no HTTP round-trip — isolating exactly the
/// stripped-base ownership contract the shadow-guard fix relies on, independent of the
/// end-to-end redirect test above.
#[test]
fn path_is_front_or_archive_owned_strips_the_pagination_suffix() {
    let taxonomies = ferropress_serve::TaxonomySet::build(
        [ferropress_serve::TaxonomyInfo {
            id: 1,
            key: "category".to_owned(),
            label: "Category".to_owned(),
            hierarchical: true,
        }],
        [(
            1,
            ferropress_serve::TermEntry {
                taxonomy_key: "category".to_owned(),
                slug: "fiction".to_owned(),
                name: "Fiction".to_owned(),
                description: String::new(),
                parent: None,
            },
        )],
    );
    let handle = ferropress_serve::TaxonomyHandle::new(taxonomies);

    // The front page: owned, with or without a paginated suffix.
    assert!(path_is_front_or_archive_owned(&handle, "/"));
    assert!(path_is_front_or_archive_owned(&handle, "/page/2"));

    // The archive: owned at its bare path AND at any of its paginated pages.
    assert!(path_is_front_or_archive_owned(&handle, "/category/fiction"));
    assert!(path_is_front_or_archive_owned(
        &handle,
        "/category/fiction/page/2"
    ));

    // A non-canonical page-number spelling doesn't parse as a suffix at all (F2), so it falls
    // back to checking the RAW path — which the archive does not own as a literal chain.
    assert!(!path_is_front_or_archive_owned(
        &handle,
        "/category/fiction/page/02"
    ));

    // An unrelated, unowned path stays unowned, with or without a paginated suffix — the
    // widened guard must not swallow every `/page/N` shape.
    assert!(!path_is_front_or_archive_owned(&handle, "/about"));
    assert!(!path_is_front_or_archive_owned(&handle, "/about/page/2"));
}
