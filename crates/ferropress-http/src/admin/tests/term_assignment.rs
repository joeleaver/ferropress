//! Taxonomy terms on posts: save-time reconcile, validation, inline new tags.

use super::*;

#[tokio::test]
async fn post_save_reconciles_terms_and_absent_field_leaves_them_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_taxonomy(&store, "category", true, true).await;
    let post = seed_post(&store, "reviewed", Status::Draft).await;
    set_author(&store, post, ann).await;
    let ed_store = &store;
    seed_user(ed_store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;
    let (_, t1) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "Fiction"})),
    )
    .await;
    let (_, t2) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "Reviews"})),
    )
    .await;
    let (t1, t2) = (t1["id"].as_u64().unwrap(), t2["id"].as_u64().unwrap());

    // The AUTHOR assigns both terms to their own post (no ManageTerms needed).
    let ann_cookie = login_cookie(&state, "ann").await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "reviewed",
            serde_json::json!({"terms": [t1, t2]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "assign: {body}");
    let mut got: Vec<u64> = body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_u64().unwrap())
        .collect();
    got.sort_unstable();
    assert_eq!(got, vec![t1.min(t2), t1.max(t2)]);

    // A save WITHOUT the terms field leaves the membership untouched (the
    // Option<Vec> contract — an absent field must never clear).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body("reviewed", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        body["terms"].as_array().unwrap().len(),
        2,
        "absent terms field must not strip the membership: {body}"
    );

    // A save with a SUBSET unlinks the removed term (set-reconcile)…
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "reviewed",
            serde_json::json!({"terms": [t2]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let kept: Vec<u64> = body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_u64().unwrap())
        .collect();
    assert_eq!(kept, vec![t2], "set-reconcile drops the removed term");

    // …and an explicit empty set clears.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body("reviewed", serde_json::json!({"terms": []}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body["terms"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn post_terms_validation_rejects_foreign_ids_and_enforces_the_multiple_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    // A NON-multiple taxonomy (one term per post) + the regular tag taxonomy.
    seed_taxonomy(&store, "series", true, false).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let post = seed_post(&store, "mine", Status::Draft).await;
    set_author(&store, post, ann).await;
    let ed = login_cookie(&state, "ed").await;
    let (_, s1) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "series", "name": "Riverbend"})),
    )
    .await;
    let (_, s2) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "series", "name": "Other"})),
    )
    .await;
    let (_, tag) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Giveaway"})),
    )
    .await;
    let (s1, s2, tag) = (
        s1["id"].as_u64().unwrap(),
        s2["id"].as_u64().unwrap(),
        tag["id"].as_u64().unwrap(),
    );

    let ann_cookie = login_cookie(&state, "ann").await;
    // A nonexistent term id is a 400 (not a silent skip, not a 404).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [999_999u64]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "bogus id: {body}");
    // A FOREIGN ObjectId (a User, not a Term) is a 400 — the type assert.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [ann.0]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "foreign id: {body}");
    // Two terms of a non-multiple taxonomy → 400; but one series + one tag is fine
    // (the cap is PER-taxonomy — Post.terms is one shared edge).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [s1, s2]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "multiple=false cap: {body}");
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [s1, tag]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "per-taxonomy cap, not global: {body}");

    // No mutation happened on the rejected saves: the membership is exactly {s1, tag}.
    let (_, detail) = do_get(&state, &ann_cookie, post.0).await;
    assert_eq!(detail["terms"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn inline_new_tags_create_then_reuse_and_reject_hierarchical() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let post = seed_post(&store, "tagged", Status::Draft).await;
    set_author(&store, post, ann).await;
    let ann_cookie = login_cookie(&state, "ann").await;

    // An AUTHOR mints a new tag inline on their own post — no ManageTerms.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Space Opera"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "inline tag: {body}");
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1);
    assert_eq!(terms[0]["slug"], "space-opera");
    assert_eq!(terms[0]["taxonomy"], "tag");
    let tag_id = terms[0]["id"].as_u64().unwrap();

    // The same name again REUSES the existing term (WP-style, by derived slug) —
    // additive on top of the current membership, and no duplicate Term row.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Space  Opera!"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1, "reuse, not a duplicate: {body}");
    assert_eq!(terms[0]["id"].as_u64().unwrap(), tag_id);

    // Inline creation NEVER mints into a hierarchical taxonomy (categories go
    // through the ManageTerms endpoint).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "category", "name": "Sneaky"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "tags-only: {body}");

    // A CONTRIBUTOR can tag their own draft too (assignment rides the edit gate).
    let cid = seed_user(&store, "con", "hunter2hunter2", "contributor").await;
    let draft = seed_post(&store, "contrib-draft", Status::Draft).await;
    set_author(&store, draft, cid).await;
    let con_cookie = login_cookie(&state, "con").await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", draft.0),
        &con_cookie,
        Some(post_save_body(
            "contrib-draft",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Fresh"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "contributor tags own draft: {body}");

    // …but NOT someone else's post (the ownership gate masks it as 404 before any
    // term work runs).
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &con_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Hijack"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
