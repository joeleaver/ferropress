//! Taxonomy archive paths: reserved slugs, page/archive path collisions, and the
//! redirect shadow-guard's write-time touch point (Slice D1).

use super::*;

/// Seed a Page row DIRECTLY (bypassing the admin handlers and their guards) — for
/// grandfathering/legacy-state tests that need a row the current guards would
/// refuse to create. Mirrors the create handler's scalar fields.
async fn seed_page(store: &Arc<dyn RhypeStore>, slug: &str, path: &str) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("uuid".to_owned(), Value::String(format!("uuid-{slug}")));
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("path".to_owned(), Value::String(path.to_owned()));
    f.insert("title".to_owned(), Value::String(format!("Page {slug}")));
    f.insert(
        "status".to_owned(),
        Value::String(Status::Draft.as_str().to_owned()),
    );
    f.insert("block_tree".to_owned(), Value::Json(one_paragraph("body")));
    f.insert("plaintext".to_owned(), Value::String("body".to_owned()));
    f.insert("menu_order".to_owned(), Value::I32(0));
    f.insert("template".to_owned(), Value::String(String::new()));
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    f.insert("updated_at".to_owned(), Value::DateTime(now_millis()));
    store
        .create(&TypeName::from("Page"), f)
        .await
        .expect("seed page")
}

#[tokio::test]
async fn reserved_root_slugs_and_archive_path_collisions_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let ed = login_cookie(&state, "ed").await;

    // Top-level content can't occupy the pagination / feed / search-engine-file URLs.
    for reserved in ["page", "feed", "robots.txt", "sitemap.xml", "sitemap-2.xml"] {
        let (st, body) = do_create(
            &state,
            &ed,
            serde_json::json!({
                "title": "X", "slug": reserved, "block_tree": one_paragraph("x"),
            }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "post slug {reserved:?}: {body}"
        );
        let (st, body) = do_json(
            &state,
            "POST",
            "/admin/api/pages",
            &ed,
            Some(serde_json::json!({
                "title": "X", "slug": reserved, "block_tree": one_paragraph("x"),
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "root page {reserved:?}: {body}"
        );
    }

    // A term whose computed archive path collides with an existing Page path is a
    // 409 — the archive would silently shadow the page.
    let (st, page) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Category landing", "slug": "category",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed parent page: {page}");
    let (st, news) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "parent": page["id"].as_u64().unwrap(),
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed nested page: {news}");
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "News"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "term archive path category/news collides with the page: {body}"
    );
}

#[tokio::test]
async fn inline_tag_archive_collision_fails_before_any_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    // A Page occupying the would-be archive path `tag/news` (root `tag` is legal —
    // only the full chain path is an archive; the bare base is not).
    let (st, root) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Tag landing", "slug": "tag", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "root page `tag`: {root}");
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "parent": root["id"].as_u64().unwrap(),
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let post = seed_post(&store, "torn", Status::Draft).await;
    let a = seed_media(&store, "media-a").await;
    let b = seed_media(&store, "media-b").await;
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "torn",
            serde_json::json!({"featured_media": a.0}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Featured B + a colliding inline tag in ONE save: the collision must 409 at
    // PLAN time, before ANY mutation — deferred into the mutation window it would
    // tear the save (featured B persisted, scalars not, no settling event: the
    // baked envelope silently diverges from the store).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "torn",
            serde_json::json!({
                "featured_media": b.0,
                "new_terms": [{"taxonomy": "tag", "name": "News"}],
            }),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "inline tag archive clash: {body}");

    let (_, detail) = do_json(
        &state,
        "GET",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        None,
    )
    .await;
    assert_eq!(
        detail["featured_media"]["id"], a.0,
        "the rejected save must not have persisted ANY of its mutations: {detail}"
    );
    assert_eq!(
        detail["terms"].as_array().map(Vec::len),
        Some(0),
        "no term was assigned: {detail}"
    );
}

#[tokio::test]
async fn page_cannot_land_on_a_term_archive_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let ed = login_cookie(&state, "ed").await;

    let (st, term) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "News"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed term: {term}");

    // The bare taxonomy base is NOT an archive path — a root page `category` is legal.
    let (st, root) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Category landing", "slug": "category",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "bare base page: {root}");
    let root_id = root["id"].as_u64().unwrap();

    // The REVERSE archive guard: a page landing on `category/news` (the term's
    // archive path) must 409 — same collision the term side refuses in the other
    // creation order.
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "parent": root_id,
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "page onto term archive: {body}");

    // Same guard on the MOVE path: a root page `news` is fine, re-parenting it
    // under `category` is not.
    let (st, page) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "root page `news`: {page}");
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{}", page["id"].as_u64().unwrap()),
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "status": "draft", "parent": root_id,
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "re-parent onto term archive: {body}"
    );
}

#[tokio::test]
async fn reserved_slugs_are_grandfathered_for_edit_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;

    // A post grandfathered at the (now reserved) slug `page`: editing in place
    // must keep working — the reservation must not brick pre-existing content.
    let post = seed_post(&store, "page", Status::Draft).await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("page", serde_json::json!({}))),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "edit-in-place at a reserved slug: {body}"
    );
    // Moving INTO (another) reserved base is still refused…
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("feed", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "moving INTO reserved is a 400");
    // …and moving OUT is fine.
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("regular", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Same for a page grandfathered at root `feed` — its own edits keep working
    // (the root segment doesn't change)…
    let page = seed_page(&store, "feed", "feed").await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{}", page.0),
        &ed,
        Some(serde_json::json!({
            "title": "Edited", "slug": "feed", "status": "draft",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "page edit-in-place at reserved root: {body}"
    );
    // …but NEW content under the grandfathered root stays refused (grandfathering
    // covers existing rows only, never grows the occupied namespace).
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Child", "slug": "child", "parent": page.0,
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "no new children under a reserved root"
    );
}

#[tokio::test]
async fn term_edit_survives_a_squatting_page_and_slug_case_is_normalized() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    let (st, term) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "News"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let term_id = term["id"].as_u64().unwrap();

    // A page squatting the term's archive path (seeded DIRECTLY — both live guards
    // refuse this state now, but legacy/corrupt data can still hold it).
    seed_page(&store, "news", "category/news").await;

    // A name-only edit keeps (slug, parent) — the archive path doesn't move, so
    // the collision guard must NOT re-check it (or the squatter would permanently
    // brick ordinary edits of this term).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{term_id}"),
        &ed,
        Some(serde_json::json!({"name": "Newsier"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "name-only edit under a squatter: {body}"
    );
    // Moving AWAY from the squatted path is fine; moving BACK onto it is a 409.
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{term_id}"),
        &ed,
        Some(serde_json::json!({"name": "Newsier", "slug": "updates"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{term_id}"),
        &ed,
        Some(serde_json::json!({"name": "Newsier", "slug": "news"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "moving back onto the squatted path"
    );

    // Explicit slugs are case-normalized (WP sanitize_title): `Rust` mints `rust`,
    // and the inline tag path REUSES it instead of creating a lowercase twin.
    let (st, rust) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Rust", "slug": "Rust"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rust["slug"], "rust", "explicit slug lowercased: {rust}");
    let rust_id = rust["id"].as_u64().unwrap();
    // The reserved set can't be dodged by case either.
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Paged", "slug": "Page"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "reserved slug in mixed case");

    let post = seed_post(&store, "cased", Status::Draft).await;
    let (st, saved) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "cased",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Rust"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    let terms = saved["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1, "reused, not duplicated: {saved}");
    assert_eq!(terms[0]["id"].as_u64(), Some(rust_id), "{saved}");
}

/// A page MOVE (a slug rename) never records a redirect FROM a path a live term archive
/// OWNS — the write-time half of the shadow-guard ([`an_archive_owned_path_wins_over_a_stale_redirect`]
/// in the public `tests` module covers the serve-time half). Without the guard this move would
/// normally record `/category/fiction -> /fiction-moved`.
///
/// The page/archive path collision this proves the guard against is one the CREATE-time
/// collision guard (Inc 1) already refuses through the normal admin flow (a real create at an
/// archive-owned path 409s) — so the precondition is seeded DIRECTLY via the store (this
/// file's own [`seed_page`], built exactly for "a row the current guards would refuse to
/// create"), mirroring how such a state could only ever arise from data that predates the
/// term (or an edge the create-time guard doesn't cover). The guard under test here is
/// [`upsert_redirect`](crate::admin::content_ops)'s, not the create-time one.
#[tokio::test]
async fn a_page_move_does_not_record_a_redirect_from_an_archive_owned_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // The live term archive at /category/fiction — seeded directly (bypassing the admin
    // term-create endpoint too, so neither guard can interfere with this precondition setup).
    let tax_id = seed_taxonomy(&store, "category", true, true).await;
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String("fiction".to_owned()));
    f.insert("name".to_owned(), Value::String("Fiction".to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String("Fiction".to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term_id = store
        .create(&TypeName::from("Term"), f)
        .await
        .expect("seed term");
    store
        .link(
            &Edge {
                type_name: TypeName::from("Term"),
                id: term_id,
                field: "taxonomy".to_owned(),
            },
            tax_id,
            HashMap::new(),
        )
        .await
        .expect("link term to taxonomy");

    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    // A page row DIRECTLY seeded at the colliding path (see the doc comment above).
    let page = seed_page(&store, "fiction", "category/fiction").await;

    // Move it (a slug rename) — record_move would ordinarily write a redirect FROM the old
    // (archive-owned) path.
    let (code, body) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{}", page.0),
        &cookie,
        Some(serde_json::json!({
            "title": "Page fiction",
            "slug": "fiction-moved",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "move save: {body}");
    assert_eq!(page_path(&store, page.0).await, "fiction-moved");

    let redirects = all_redirects(&store).await;
    assert!(
        !redirects
            .iter()
            .any(|(from, _)| from == "/category/fiction"),
        "a redirect must NOT be recorded from a path a live term archive owns; redirects: {redirects:?}"
    );
}

/// The comments feed's paths (`comments/feed`, `comments/feed/atom`) are served ahead of
/// content, so no page may take them: not on create, not by renaming a child onto one, and not
/// by renaming a parent so a child lands on one. A page called `comments` is fine.
#[tokio::test]
async fn no_page_may_take_the_comments_feed_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;
    let page_body = |title: &str, slug: &str, parent: Option<u64>| {
        serde_json::json!({
            "title": title, "slug": slug, "status": "draft", "parent": parent,
            "block_tree": one_paragraph("x"),
        })
    };
    let create = |body| do_json(&state, "POST", "/admin/api/pages", &ed, Some(body));

    let (st, comments) = create(page_body("Comments", "comments", None)).await;
    assert_eq!(st, StatusCode::OK, "a page called `comments`: {comments}");
    let comments_id = comments["id"].as_u64().unwrap();
    let (st, body) = create(page_body("Feed", "feed", Some(comments_id))).await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "create at comments/feed: {body}"
    );

    // Renaming a child onto it.
    let (st, child) = create(page_body("Notes", "notes", Some(comments_id))).await;
    assert_eq!(st, StatusCode::OK, "{child}");
    let child_uri = format!("/admin/api/pages/{}", child["id"].as_u64().unwrap());
    let (st, body) = do_json(
        &state,
        "PUT",
        &child_uri,
        &ed,
        Some(page_body("Notes", "feed", Some(comments_id))),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "rename onto comments/feed: {body}"
    );

    // Renaming a parent so its `feed` child lands on comments/feed.
    let (st, talk) = create(page_body("Talk", "talk", None)).await;
    assert_eq!(st, StatusCode::OK, "{talk}");
    let talk_id = talk["id"].as_u64().unwrap();
    let (st, body) = create(page_body("Feed", "feed", Some(talk_id))).await;
    assert_eq!(st, StatusCode::OK, "talk/feed is an ordinary path: {body}");
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{comments_id}"),
        &ed,
        Some(page_body("Comments", "old-comments", None)),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "free the `comments` slug: {body}");
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{talk_id}"),
        &ed,
        Some(page_body("Talk", "comments", None)),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "a parent rename carrying a child onto comments/feed: {body}"
    );
}
