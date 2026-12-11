//! Term names among siblings (issue #176): several inline tags of one save that share a
//! slug, the tag suggestions' matching, and a rename onto a sibling's name. Through the
//! admin API and MCP, which both call the one Terms service.

use serde_json::json;

use super::*;
use crate::mcp::tests::{ok, refused, token_for};

/// Admin `POST /admin/api/terms`; the new term's JSON.
async fn create_term(state: &AppState, cookie: &str, body: serde_json::Value) -> serde_json::Value {
    let (st, made) = do_json(state, "POST", "/admin/api/terms", cookie, Some(body)).await;
    assert_eq!(st, StatusCode::OK, "{made}");
    made
}

/// Save `post` with `new_terms`; the post's terms as `(name, slug)`, name-sorted.
async fn save_with_tags(
    state: &AppState,
    cookie: &str,
    post: ObjectId,
    names: &[&str],
) -> Vec<(String, String)> {
    let new_terms: Vec<_> = names
        .iter()
        .map(|n| json!({"taxonomy": "tag", "name": n}))
        .collect();
    let (st, body) = do_json(
        state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        cookie,
        Some(post_save_body(
            "tagged",
            json!({"terms": [], "new_terms": new_terms}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["name"].as_str().unwrap().to_owned(),
                t["slug"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The tag-field search: the names the suggestions show for `q`.
async fn suggested(state: &AppState, cookie: &str, q: &str) -> Vec<String> {
    let (st, found) = do_json(
        state,
        "GET",
        &format!(
            "/admin/api/terms?taxonomy=tag&counts=0&limit=8&q={}",
            percent_encoding::utf8_percent_encode(q, percent_encoding::NON_ALPHANUMERIC)
        ),
        cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{found}");
    found["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn inline_tags_sharing_a_slug_in_one_save_end_as_saving_them_one_by_one_would() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    let cookie = admin_cookie(&state, &store).await;
    let post = seed_post(&store, "tagged", Status::Draft).await;
    // A tag slugged before accent folding: `Café` → `caf`.
    create_term(
        &state,
        &cookie,
        json!({"taxonomy": "tag", "name": "Café", "slug": "caf"}),
    )
    .await;

    // `Café` reuses that term by its name; `Cafe` (also slugged `cafe`) is another tag,
    // as it would be saved on its own.
    let terms = save_with_tags(&state, &cookie, post, &["Café", "Cafe"]).await;
    assert_eq!(
        terms,
        [
            ("Cafe".to_owned(), "cafe".to_owned()),
            ("Café".to_owned(), "caf".to_owned()),
        ]
    );

    // Two NEW tags slugged alike (`C++`, `C#` → `c`): the second is the tag the first
    // just made, as the next save would find it by its slug. One tag, attached once.
    let terms = save_with_tags(&state, &cookie, post, &["C++", "C#"]).await;
    assert_eq!(terms, [("C++".to_owned(), "c".to_owned())]);

    // MCP's post tools save the same way: `CRÈME` reuses the legacy `Crème` (slugged
    // `crme`) by its name, and `creme` is a tag of its own.
    create_term(
        &state,
        &cookie,
        json!({"taxonomy": "tag", "name": "Crème", "slug": "crme"}),
    )
    .await;
    let token = token_for(&store, "eve", "editor").await;
    let made = ok(
        &state,
        &token,
        "create_post",
        json!({
            "title": "Dessert",
            "new_terms": [
                {"taxonomy": "tag", "name": "CRÈME"},
                {"taxonomy": "tag", "name": "creme"},
            ],
        }),
    )
    .await;
    let read = ok(&state, &token, "get_post", json!({"id": made["id"]})).await;
    let mut names: Vec<&str> = read["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Crème", "creme"], "{read}");
}

#[tokio::test]
async fn tag_suggestions_match_the_name_not_its_slug_form() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    let cookie = admin_cookie(&state, &store).await;
    for (name, slug) in [("C++", "cpp"), ("Café", "caf"), ("Seaglass", "sea-glass")] {
        create_term(
            &state,
            &cookie,
            json!({"taxonomy": "tag", "name": name, "slug": slug}),
        )
        .await;
    }

    // `C#` and `C++` slugify alike, but neither name holds the other.
    assert!(suggested(&state, &cookie, "C#").await.is_empty());
    assert_eq!(suggested(&state, &cookie, "c+").await, ["C++"]);
    // Case and accents are ignored, as WordPress's tag search ignores them.
    assert_eq!(suggested(&state, &cookie, "CAFE").await, ["Café"]);
    // The term a save would reuse for the typed text (its stored slug is the text's
    // slug) is always suggested.
    assert_eq!(suggested(&state, &cookie, "Sea Glass").await, ["Seaglass"]);

    // MCP's list_terms searches the same way.
    let token = token_for(&store, "eve", "editor").await;
    let found = ok(
        &state,
        &token,
        "list_terms",
        json!({"taxonomy": "tag", "q": "C#"}),
    )
    .await;
    assert_eq!(found["terms"], json!([]), "{found}");
}

#[tokio::test]
async fn renaming_or_moving_a_term_onto_a_siblings_name_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_taxonomy(&store, "tag", false, true).await;
    seed_taxonomy(&store, "category", true, true).await;
    let cookie = admin_cookie(&state, &store).await;
    let update = |id: u64, body: serde_json::Value| {
        let (state, cookie) = (state.clone(), cookie.clone());
        async move {
            do_json(
                &state,
                "PUT",
                &format!("/admin/api/terms/{id}"),
                &cookie,
                Some(body),
            )
            .await
        }
    };
    let id = |v: serde_json::Value| v["id"].as_u64().unwrap();

    create_term(&state, &cookie, json!({"taxonomy": "tag", "name": "Rust"})).await;
    let go = id(create_term(&state, &cookie, json!({"taxonomy": "tag", "name": "Go"})).await);
    // A rename onto a sibling's name, in any case, is a 409 naming that sibling.
    let (st, body) = update(go, json!({"name": "RUST", "slug": "go"})).await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("\\\"Rust\\\""), "{body}");
    // A rename to another name, or a change of case of its own, is fine.
    let (st, body) = update(go, json!({"name": "GO", "slug": "go"})).await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Moving a category under a parent that already has a child of its name.
    let news = id(create_term(
        &state,
        &cookie,
        json!({"taxonomy": "category", "name": "News"}),
    )
    .await);
    create_term(
        &state,
        &cookie,
        json!({"taxonomy": "category", "name": "Local", "parent": news}),
    )
    .await;
    let local = id(create_term(
        &state,
        &cookie,
        json!({"taxonomy": "category", "name": "Local", "slug": "local-top"}),
    )
    .await);
    let (st, body) = update(
        local,
        json!({"name": "Local", "slug": "local-top", "parent": news}),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");

    // A deliberate pair of same-named siblings (made with a slug of its own) stays
    // editable while its name is left alone.
    let twin = id(create_term(
        &state,
        &cookie,
        json!({"taxonomy": "tag", "name": "Rust", "slug": "rust-2"}),
    )
    .await);
    let (st, body) = update(
        twin,
        json!({"name": "Rust", "slug": "rust-2", "description": "the language"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // MCP's update_term is refused the same way.
    let token = token_for(&store, "eve", "editor").await;
    assert_eq!(
        refused(
            &state,
            &token,
            "update_term",
            json!({"id": go, "name": "rust"})
        )
        .await,
        "conflict"
    );
}
