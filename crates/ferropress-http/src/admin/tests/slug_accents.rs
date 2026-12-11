//! Slugs derived from non-ASCII names and titles, through the admin API: accents fold
//! to base letters (`Café` → `cafe`), other scripts are kept, and a new inline tag
//! reuses a term slugged before accent folding (`Café` stored as `caf`).

use super::*;

/// POST a new post with only a title; its derived slug.
async fn derived_post_slug(state: &AppState, cookie: &str, title: &str) -> String {
    let (st, body) = do_json(
        state,
        "POST",
        "/admin/api/posts",
        cookie,
        Some(serde_json::json!({"title": title, "block_tree": one_paragraph("x")})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create {title:?}: {body}");
    let id = body["id"].as_u64().unwrap();
    let (st, detail) = do_get(state, cookie, id).await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    detail["slug"].as_str().expect("slug").to_owned()
}

#[tokio::test]
async fn a_post_title_with_accents_derives_a_folded_slug() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    assert_eq!(
        derived_post_slug(&state, &cookie, "Café test").await,
        "cafe-test"
    );
    assert_eq!(
        derived_post_slug(&state, &cookie, "Straße & Ünïcödé").await,
        "strasse-unicode"
    );
    assert_eq!(derived_post_slug(&state, &cookie, "日本語").await, "日本語");
    assert_eq!(
        derived_post_slug(&state, &cookie, "Привет Мир").await,
        "привет-мир"
    );
}

#[tokio::test]
async fn a_term_name_with_accents_derives_a_folded_slug() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    let cookie = admin_cookie(&state, &store).await;

    for (name, want) in [
        ("Café", "cafe"),
        ("Crème Brûlée", "creme-brulee"),
        ("日本語", "日本語"),
    ] {
        let (st, term) = do_json(
            &state,
            "POST",
            "/admin/api/terms",
            &cookie,
            Some(serde_json::json!({"taxonomy": "tag", "name": name})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "create {name:?}: {term}");
        assert_eq!(term["slug"], want, "{name:?}: {term}");
        assert_eq!(term["name"], name);
    }
}

#[tokio::test]
async fn an_inline_tag_reuses_a_term_slugged_before_accent_folding() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    let cookie = admin_cookie(&state, &store).await;
    let post = seed_post(&store, "tagged", Status::Draft).await;

    // A tag made before accent folding: `Café` slugged `caf` (stored slugs never
    // change, so this term keeps it).
    let (st, legacy) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Café", "slug": "caf"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy}");
    let legacy_id = legacy["id"].as_u64().unwrap();

    // The tag-field search the admin SPA suggests from finds it by the folded name.
    let (_, found) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=cafe",
        &cookie,
        None,
    )
    .await;
    let found = found["terms"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["id"].as_u64().unwrap(), legacy_id);

    // A new `Café` (slug `cafe`) reuses it rather than minting a second `Café`.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Café"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1, "{body}");
    assert_eq!(terms[0]["id"].as_u64().unwrap(), legacy_id);
    assert_eq!(terms[0]["slug"], "caf", "the stored slug is unchanged");
    let (_, all) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag",
        &cookie,
        None,
    )
    .await;
    assert_eq!(
        all["terms"].as_array().unwrap().len(),
        1,
        "no duplicate: {all}"
    );

    // `Caf` (slug `caf`) matches the term's stored slug, as an exact slug always has.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Caf"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let caf: Vec<_> = body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["id"].as_u64().unwrap(),
                t["slug"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        caf,
        vec![(legacy_id, "caf".to_owned())],
        "stored slug `caf` matched: {body}"
    );
}

#[tokio::test]
async fn creating_a_term_named_like_a_sibling_is_refused_as_wordpress_does() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    seed_taxonomy(&store, "category", true, true).await;
    let cookie = admin_cookie(&state, &store).await;
    let create = |body: serde_json::Value| {
        let (state, cookie) = (state.clone(), cookie.clone());
        async move { do_json(&state, "POST", "/admin/api/terms", &cookie, Some(body)).await }
    };

    // Terms slugged before accent folding: `Café` → `caf`.
    for tax in ["tag", "category"] {
        let (st, body) =
            create(serde_json::json!({"taxonomy": tax, "name": "Café", "slug": "caf"})).await;
        assert_eq!(st, StatusCode::OK, "{tax}: {body}");
    }

    // A second `Café` with a derived slug (`cafe`) would be a duplicate of the
    // name: refused, in a flat taxonomy and a hierarchical one.
    for tax in ["tag", "category"] {
        let (st, body) = create(serde_json::json!({"taxonomy": tax, "name": "café"})).await;
        assert_eq!(st, StatusCode::CONFLICT, "{tax}: {body}");
        assert!(
            body.to_string().contains("Café"),
            "names the existing term: {body}"
        );
    }

    // A term of the same name with a slug of the caller's own is a deliberate
    // second term (WordPress allows it), in either kind of taxonomy.
    for tax in ["tag", "category"] {
        let (st, body) =
            create(serde_json::json!({"taxonomy": tax, "name": "Café", "slug": "cafe-2"})).await;
        assert_eq!(st, StatusCode::OK, "{tax}: {body}");
    }

    // Names that only slugify alike are different terms: `C#` beside `C++`
    // (slugged `cpp`) gets its own derived slug `c`.
    for tax in ["tag", "category"] {
        let (st, body) =
            create(serde_json::json!({"taxonomy": tax, "name": "C++", "slug": "cpp"})).await;
        assert_eq!(st, StatusCode::OK, "{tax}: {body}");
        let (st, body) = create(serde_json::json!({"taxonomy": tax, "name": "C#"})).await;
        assert_eq!(st, StatusCode::OK, "{tax}: {body}");
        assert_eq!(body["slug"], "c", "{tax}: {body}");
    }
}

#[tokio::test]
async fn an_inline_tag_reuses_only_a_term_of_the_same_name() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    let cookie = admin_cookie(&state, &store).await;
    let post = seed_post(&store, "tagged", Status::Draft).await;
    let (st, cpp) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({"taxonomy": "tag", "name": "C++", "slug": "cpp"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cpp}");

    // `C#` slugifies to `c` as `C++` does, but is another tag.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "C#"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1, "{body}");
    assert_ne!(terms[0]["id"], cpp["id"], "a new tag, not C++: {body}");
    assert_eq!(terms[0]["name"], "C#");
    assert_eq!(terms[0]["slug"], "c");
}
