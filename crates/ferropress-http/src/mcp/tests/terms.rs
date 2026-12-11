//! Category and tag tools end to end: the admin's term rules, roles and side effects,
//! through `/mcp`, and the result on the public site.

use super::*;

/// A site with the two stock taxonomies: hierarchical `category`, flat `tag`.
async fn site_with_taxonomies() -> (tempfile::TempDir, Arc<dyn RhypeStore>, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);
    (dir, store, state)
}

/// What the server's regeneration worker does on a `Term` change event: reload the
/// live taxonomy set the public site routes archives by. These tests drive the
/// router without that worker, so they apply it by hand after term writes.
async fn site_sees_term_changes(store: &Arc<dyn RhypeStore>, state: &AppState) {
    state.taxonomies.set(
        ferropress_serve::load_taxonomies(store)
            .await
            .expect("load taxonomies"),
    );
}

/// Create a term; return its id.
async fn term(state: &AppState, token: &str, args: Value) -> u64 {
    ok(state, token, "create_term", args).await["id"]
        .as_u64()
        .unwrap()
}

#[tokio::test]
async fn a_nested_category_holds_a_post_and_its_archive_is_served() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let token = token_for(&store, "eve", "editor").await;

    let taxonomies = ok(&state, &token, "list_taxonomies", json!({})).await;
    let keys: Vec<(&str, bool)> = taxonomies["taxonomies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["key"].as_str().unwrap(),
                t["hierarchical"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(keys, [("category", true), ("tag", false)]);

    let fiction = term(
        &state,
        &token,
        json!({ "taxonomy": "category", "name": "Fiction", "description": "Made up." }),
    )
    .await;
    let created = ok(
        &state,
        &token,
        "create_term",
        json!({ "taxonomy": "category", "name": "Space Opera", "parent": fiction }),
    )
    .await;
    assert_eq!(created["slug"], "space-opera");
    assert_eq!(created["parent"], fiction);
    let opera = created["id"].as_u64().unwrap();

    let listed = ok(
        &state,
        &token,
        "list_terms",
        json!({ "taxonomy": "category" }),
    )
    .await;
    let rows: Vec<(u64, Value, u64)> = listed["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["id"].as_u64().unwrap(),
                t["parent"].clone(),
                t["depth"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [(fiction, Value::Null, 0), (opera, json!(fiction), 1)]
    );
    assert_eq!(listed["truncated"], false);

    // The id the term tools answer is the id the post tools take.
    let post = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Among the Stars", "markdown": "Ships.", "status": "published", "terms": [opera] }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let read = ok(&state, &token, "get_post", json!({ "id": post })).await;
    assert_eq!(
        read["terms"],
        json!([{ "id": opera, "name": "Space Opera", "slug": "space-opera", "taxonomy": "category" }])
    );

    let detail = ok(&state, &token, "get_term", json!({ "id": opera })).await;
    assert_eq!(detail["taxonomy"], "category");
    assert_eq!(detail["url"], "/category/fiction/space-opera");
    assert_eq!(detail["depth"], 1);
    assert_eq!(detail["count"], 1);
    assert_eq!(
        ok(&state, &token, "get_term", json!({ "id": fiction })).await["description"],
        "Made up."
    );

    site_sees_term_changes(&store, &state).await;
    let (status, html) = public_get(&state, "/category/fiction/space-opera").await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("Among the Stars"), "{html}");
}

#[tokio::test]
async fn renaming_a_slug_moves_the_archive_and_its_subtree() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let token = token_for(&store, "eve", "editor").await;
    let fiction = term(
        &state,
        &token,
        json!({ "taxonomy": "category", "name": "Fiction", "description": "Kept." }),
    )
    .await;
    let opera = term(
        &state,
        &token,
        json!({ "taxonomy": "category", "name": "Space Opera", "parent": fiction }),
    )
    .await;
    ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Among the Stars", "status": "published", "terms": [opera] }),
    )
    .await;
    site_sees_term_changes(&store, &state).await;
    assert_eq!(
        public_get(&state, "/category/fiction/space-opera").await.0,
        StatusCode::OK
    );

    let renamed = ok(
        &state,
        &token,
        "update_term",
        json!({ "id": fiction, "slug": "sf" }),
    )
    .await;
    assert_eq!(renamed["slug"], "sf");
    assert_eq!(renamed["name"], "Fiction", "an absent name is kept");
    let kept = ok(&state, &token, "get_term", json!({ "id": fiction })).await;
    assert_eq!(
        kept["description"], "Kept.",
        "an absent description is kept"
    );
    assert_eq!(kept["rev"], renamed["rev"]);
    assert_eq!(
        ok(&state, &token, "get_term", json!({ "id": opera })).await["url"],
        "/category/sf/space-opera"
    );

    site_sees_term_changes(&store, &state).await;
    let (status, html) = public_get(&state, "/category/sf/space-opera").await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("Among the Stars"));
    // As in the admin, a term's old archive URL redirects to its new one (the live-site
    // tests in `crate::tests::term_redirects` check where to). This harness has no regen
    // loop, so the redirect table is reloaded by hand, as the taxonomy set is.
    state.redirects.set(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    assert_eq!(
        public_get(&state, "/category/fiction/space-opera").await.0,
        StatusCode::MOVED_PERMANENTLY
    );

    // top_level moves the child out; the absent fields stay.
    let moved = ok(
        &state,
        &token,
        "update_term",
        json!({ "id": opera, "top_level": true }),
    )
    .await;
    assert_eq!(moved["parent"], Value::Null);
    assert_eq!(moved["slug"], "space-opera");
    site_sees_term_changes(&store, &state).await;
    assert_eq!(
        public_get(&state, "/category/space-opera").await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_stale_rev_is_a_conflict_and_changes_nothing() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let token = token_for(&store, "eve", "editor").await;
    let created = ok(
        &state,
        &token,
        "create_term",
        json!({ "taxonomy": "tag", "name": "Rust" }),
    )
    .await;
    let id = created["id"].as_u64().unwrap();
    let first_rev = created["rev"].as_i64().unwrap();

    // Someone else renames it after this agent read it.
    let after = ok(
        &state,
        &token,
        "update_term",
        json!({ "id": id, "name": "Rust lang", "expected_rev": first_rev }),
    )
    .await;
    assert!(after["rev"].as_i64().unwrap() > first_rev);

    assert_eq!(
        refused(
            &state,
            &token,
            "update_term",
            json!({ "id": id, "name": "Oxide", "expected_rev": first_rev }),
        )
        .await,
        "conflict"
    );
    assert_eq!(
        ok(&state, &token, "get_term", json!({ "id": id })).await["name"],
        "Rust lang"
    );
}

#[tokio::test]
async fn deleting_a_term_rehomes_its_children_and_unassigns_its_posts() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let token = token_for(&store, "eve", "editor").await;
    let top = term(
        &state,
        &token,
        json!({ "taxonomy": "category", "name": "Top" }),
    )
    .await;
    let middle = term(
        &state,
        &token,
        json!({ "taxonomy": "category", "name": "Middle", "parent": top }),
    )
    .await;
    let leaf = term(
        &state,
        &token,
        json!({ "taxonomy": "category", "name": "Leaf", "parent": middle }),
    )
    .await;
    let post = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Filed", "terms": [middle, leaf] }),
    )
    .await["id"]
        .as_u64()
        .unwrap();

    let answer = ok(&state, &token, "delete_term", json!({ "id": middle })).await;
    assert_eq!(answer, json!({ "deleted": middle }));

    assert_eq!(
        refused(&state, &token, "get_term", json!({ "id": middle })).await,
        "not_found"
    );
    let leaf_now = ok(&state, &token, "get_term", json!({ "id": leaf })).await;
    assert_eq!(
        leaf_now["parent"], top,
        "the child moves up to the deleted term's parent"
    );
    assert_eq!(leaf_now["url"], "/category/top/leaf");
    let terms: Vec<u64> = ok(&state, &token, "get_post", json!({ "id": post })).await["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_u64().unwrap())
        .collect();
    assert_eq!(
        terms,
        [leaf],
        "the post keeps everything but the deleted term"
    );
}

#[tokio::test]
async fn reading_needs_content_rights_and_writing_needs_an_editor() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let editor = token_for(&store, "eve", "editor").await;
    let author = token_for(&store, "ann", "author").await;
    let subscriber = token_for(&store, "sam", "subscriber").await;
    let id = term(
        &state,
        &editor,
        json!({ "taxonomy": "category", "name": "News" }),
    )
    .await;

    // An Author picks from the vocabulary but can't change it.
    ok(&state, &author, "list_taxonomies", json!({})).await;
    ok(
        &state,
        &author,
        "list_terms",
        json!({ "taxonomy": "category" }),
    )
    .await;
    ok(&state, &author, "get_term", json!({ "id": id })).await;
    for (tool, args) in [
        (
            "create_term",
            json!({ "taxonomy": "category", "name": "Mine" }),
        ),
        ("update_term", json!({ "id": id, "name": "Renamed" })),
        ("delete_term", json!({ "id": id })),
    ] {
        assert_eq!(
            refused(&state, &author, tool, args).await,
            "forbidden",
            "{tool}"
        );
    }
    assert_eq!(
        ok(&state, &editor, "get_term", json!({ "id": id })).await["name"],
        "News"
    );

    // A Subscriber edits no content, so doesn't read the vocabulary either.
    assert_eq!(
        refused(
            &state,
            &subscriber,
            "list_terms",
            json!({ "taxonomy": "category" })
        )
        .await,
        "forbidden"
    );
    assert_eq!(
        refused(&state, &subscriber, "list_taxonomies", json!({})).await,
        "forbidden"
    );
}

#[tokio::test]
async fn bad_terms_are_refused_with_the_admins_reasons() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let token = token_for(&store, "eve", "editor").await;
    let rust = term(&state, &token, json!({ "taxonomy": "tag", "name": "Rust" })).await;

    for (tool, args, kind) in [
        ("get_term", json!({ "id": 999_999 }), "not_found"),
        (
            "update_term",
            json!({ "id": 999_999, "name": "x" }),
            "not_found",
        ),
        ("delete_term", json!({ "id": 999_999 }), "not_found"),
        ("list_terms", json!({ "taxonomy": "nope" }), "not_found"),
        (
            "create_term",
            json!({ "taxonomy": "nope", "name": "x" }),
            "not_found",
        ),
        // Tags are flat: no parents.
        (
            "create_term",
            json!({ "taxonomy": "tag", "name": "Child", "parent": rust }),
            "invalid_input",
        ),
        // "page" is the pagination token in archive URLs.
        (
            "create_term",
            json!({ "taxonomy": "tag", "name": "Paged", "slug": "page" }),
            "invalid_input",
        ),
        // Slugs are unique among siblings.
        (
            "create_term",
            json!({ "taxonomy": "tag", "name": "Rust again", "slug": "rust" }),
            "conflict",
        ),
        (
            "update_term",
            json!({ "id": rust, "parent": rust, "top_level": true }),
            "invalid_input",
        ),
        (
            "update_term",
            json!({ "id": rust, "name": " " }),
            "invalid_input",
        ),
    ] {
        assert_eq!(
            refused(&state, &token, tool, args.clone()).await,
            kind,
            "{tool} {args}"
        );
    }

    let tags = ok(&state, &token, "list_terms", json!({ "taxonomy": "tag" })).await;
    assert_eq!(tags["terms"].as_array().unwrap().len(), 1, "{tags}");
}

#[tokio::test]
async fn list_terms_filters_and_bounds_like_the_tag_picker() {
    let (_dir, store, state) = site_with_taxonomies().await;
    let token = token_for(&store, "eve", "editor").await;
    let mut ids = Vec::new();
    for name in ["Sea Glass", "Seaweed", "Sand"] {
        ids.push(term(&state, &token, json!({ "taxonomy": "tag", "name": name })).await);
    }
    ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Beachcombing", "status": "published", "terms": [ids[0]] }),
    )
    .await;

    let counted = ok(&state, &token, "list_terms", json!({ "taxonomy": "tag" })).await;
    assert_eq!(counted["terms"][0]["name"], "Sand");
    assert_eq!(counted["terms"][1]["name"], "Sea Glass");
    assert_eq!(counted["terms"][1]["count"], 1, "counts are on by default");

    let found = ok(
        &state,
        &token,
        "list_terms",
        json!({ "taxonomy": "tag", "q": "sea", "limit": 1, "counts": false }),
    )
    .await;
    let names: Vec<&str> = found["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Sea Glass"]);
    assert_eq!(found["truncated"], true);
    assert_eq!(
        found["terms"][0]["count"], 0,
        "counts: false skips counting"
    );
}
