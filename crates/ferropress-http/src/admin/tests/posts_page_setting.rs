//! The posts page setting (`reading.page_for_posts`) through the settings API: offered in the
//! schema beside the homepage choice, refused unless it names a published page other than the
//! homepage, and reported to the trash confirm as `is_posts_page`.

use super::*;

const POSTS_PAGE: &str = "reading.page_for_posts";
const FRONT_PAGE: &str = "reading.page_on_front";

/// PUT the settings `values` → (status, body).
async fn save(
    state: &AppState,
    cookie: &str,
    values: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    req(
        state,
        "PUT",
        "/admin/api/settings",
        cookie,
        Some(serde_json::json!({ "values": values })),
    )
    .await
}

/// Assert a save was refused with a 400 on `field`, its message containing `says`.
fn assert_refused(got: (StatusCode, serde_json::Value), field: &str, says: &str) {
    assert_eq!(got.0, StatusCode::BAD_REQUEST, "{}", got.1);
    assert_eq!(got.1["field"], field, "{}", got.1);
    let message = got.1["error"].as_str().unwrap_or_default();
    assert!(message.contains(says), "{message:?} should say {says:?}");
}

/// The stored settings values.
async fn values(state: &AppState, cookie: &str) -> serde_json::Value {
    let (code, body) = req(state, "GET", "/admin/api/settings", cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    body["values"].clone()
}

#[tokio::test]
async fn the_schema_offers_a_posts_page_beside_the_homepage() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, body) = req(&state, "GET", "/admin/api/settings", &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let field = body["schema"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["fields"].as_array().unwrap().iter())
        .find(|f| f["key"] == POSTS_PAGE)
        .cloned()
        .unwrap_or_else(|| panic!("no {POSTS_PAGE} field in {body}"));
    assert_eq!(field["label"], "Posts page");
    assert!(
        field.to_string().contains("\"page\""),
        "a page picker: {field}"
    );
    assert_eq!(body["values"][POSTS_PAGE], serde_json::Value::Null);
}

#[tokio::test]
async fn a_published_page_other_than_the_homepage_is_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let home = create_page(&state, &cookie, "home", None, "published").await;
    let blog = create_page(&state, &cookie, "blog", None, "published").await;
    let values_in = serde_json::json!({
        "reading.show_on_front": "page", FRONT_PAGE: home, POSTS_PAGE: blog });
    let (code, body) = save(&state, &cookie, values_in).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(values(&state, &cookie).await[POSTS_PAGE], blog);

    // Clearing it is always allowed.
    let (code, body) = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: null })).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(
        values(&state, &cookie).await[POSTS_PAGE],
        serde_json::Value::Null
    );
}

#[tokio::test]
async fn the_posts_page_must_be_a_published_page() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let draft = create_page(&state, &cookie, "draft", None, "draft").await;
    let (code, post) = do_create(
        &state,
        &cookie,
        post_save_body("a-post", serde_json::json!({ "status": "published" })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{post}");
    let post = post["id"].as_u64().unwrap();

    let got = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: draft })).await;
    assert_refused(got, POSTS_PAGE, "must be published");
    let got = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: post })).await;
    assert_refused(got, POSTS_PAGE, "must be a page");
    let got = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: 987_654 })).await;
    assert_refused(got, POSTS_PAGE, "must be a page");
    assert_eq!(
        values(&state, &cookie).await[POSTS_PAGE],
        serde_json::Value::Null,
        "nothing refused was stored"
    );
}

#[tokio::test]
async fn the_posts_page_and_the_homepage_must_differ_whichever_side_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let home = create_page(&state, &cookie, "home", None, "published").await;
    let blog = create_page(&state, &cookie, "blog", None, "published").await;
    let (code, body) = save(
        &state,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "page", FRONT_PAGE: home, POSTS_PAGE: blog }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");

    // The posts page moved onto the homepage: refused on the posts page.
    let got = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: home })).await;
    assert_refused(got, POSTS_PAGE, "must be different pages");
    // The homepage moved onto the posts page: refused on the homepage.
    let got = save(&state, &cookie, serde_json::json!({ FRONT_PAGE: blog })).await;
    assert_refused(got, FRONT_PAGE, "must be different pages");
    // Both at once onto one page: refused on the posts page.
    let other = create_page(&state, &cookie, "other", None, "published").await;
    let got = save(
        &state,
        &cookie,
        serde_json::json!({ FRONT_PAGE: other, POSTS_PAGE: other }),
    )
    .await;
    assert_refused(got, POSTS_PAGE, "must be different pages");
    // Swapping them in one save is fine.
    let (code, body) = save(
        &state,
        &cookie,
        serde_json::json!({ FRONT_PAGE: blog, POSTS_PAGE: home }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
}

/// A posts page that was valid when chosen and later unpublished stays stored, and a save of
/// other settings is not refused for a choice it didn't make.
#[tokio::test]
async fn an_unpublished_posts_page_does_not_block_other_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let blog = create_page(&state, &cookie, "blog", None, "published").await;
    let (code, body) = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: blog })).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (code, body) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{blog}"),
        &cookie,
        Some(serde_json::json!({
            "title": "Page blog", "slug": "blog", "status": "draft",
            "block_tree": one_paragraph("body"), "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "unpublish: {body}");

    // The settings form sends every value back, the stale posts page included.
    let mut all = values(&state, &cookie).await;
    all["site.title"] = serde_json::json!("Renamed");
    let (code, body) = save(&state, &cookie, all).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let now = values(&state, &cookie).await;
    assert_eq!(now["site.title"], "Renamed");
    assert_eq!(now[POSTS_PAGE], blog, "the choice is kept");
}

#[tokio::test]
async fn the_trash_confirm_knows_the_posts_page() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let home = create_page(&state, &cookie, "home", None, "published").await;
    let blog = create_page(&state, &cookie, "blog", None, "published").await;
    let is_posts_page = |page: serde_json::Value| page["is_posts_page"].clone();
    let page = |id: u64| {
        let state = state.clone();
        let cookie = cookie.clone();
        async move {
            let (code, page) = req(
                &state,
                "GET",
                &format!("/admin/api/pages/{id}"),
                &cookie,
                None,
            )
            .await;
            assert_eq!(code, StatusCode::OK, "{page}");
            page
        }
    };

    // Chosen, but without a static homepage it isn't in effect (as in WordPress).
    let (code, body) = save(&state, &cookie, serde_json::json!({ POSTS_PAGE: blog })).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(is_posts_page(page(blog).await), false);

    let (code, body) = save(
        &state,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "page", FRONT_PAGE: home }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(is_posts_page(page(blog).await), true);
    assert_eq!(is_posts_page(page(home).await), false);

    let (_, list) = req(&state, "GET", "/admin/api/pages", &cookie, None).await;
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == blog)
        .cloned()
        .unwrap();
    assert_eq!(row["is_posts_page"], true, "the list's rows carry it too");
}
