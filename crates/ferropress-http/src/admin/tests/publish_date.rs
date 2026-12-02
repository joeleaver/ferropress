//! The publish date (`published_at`): stamped by the admin on an entry's FIRST
//! publish and never moved after, and what the public home page, term archives
//! and feeds order by and print.

use super::*;

use ferropress_core::publish::PUBLISHED_AT;

/// The stored `published_at` of a `type_name` row.
async fn stored_date(store: &Arc<dyn RhypeStore>, type_name: &str, id: u64) -> Option<i64> {
    store
        .get(&TypeName::from(type_name), ObjectId(id))
        .await
        .expect("get row")
        .get(PUBLISHED_AT)
        .and_then(Value::as_datetime)
}

/// Overwrite a row's `published_at` directly, so a later save that wrongly
/// re-stamps "now" is visible even inside the same millisecond.
async fn pin_date(store: &Arc<dyn RhypeStore>, type_name: &str, id: u64, ms: i64) {
    let mut patch: FieldMap = HashMap::new();
    patch.insert(PUBLISHED_AT.to_owned(), Value::DateTime(ms));
    store
        .update(&TypeName::from(type_name), ObjectId(id), patch)
        .await
        .expect("pin date");
}

/// `PUT /admin/api/posts/{id}` with a full body; asserts 200.
async fn save_post(state: &AppState, cookie: &str, id: u64, body: serde_json::Value) {
    let (code, resp) = send(
        state,
        "PUT",
        &format!("/admin/api/posts/{id}"),
        cookie,
        Some(body),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "save post {id}: {resp}");
}

/// `POST /admin/api/posts`; asserts 200 and returns the new id.
async fn create_post(state: &AppState, cookie: &str, body: serde_json::Value) -> u64 {
    let (code, resp) = do_create(state, cookie, body).await;
    assert_eq!(code, StatusCode::OK, "create post: {resp}");
    resp["id"].as_u64().expect("create returns an id")
}

/// One GET through the real router → (status, body).
async fn public_get(state: &AppState, path: &str) -> (StatusCode, String) {
    let resp = router(state.clone())
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).expect("utf-8"))
}

/// The byte offsets of each needle in `haystack`, panicking on a missing one —
/// so `positions(..)` being sorted proves the listing order.
fn positions(haystack: &str, needles: &[&str], what: &str) -> Vec<usize> {
    needles
        .iter()
        .map(|n| {
            haystack
                .find(n)
                .unwrap_or_else(|| panic!("{what} is missing {n:?}:\n{haystack}"))
        })
        .collect()
}

fn assert_in_order(haystack: &str, needles: &[&str], what: &str) {
    let at = positions(haystack, needles, what);
    assert!(
        at.windows(2).all(|w| w[0] < w[1]),
        "{what} must list {needles:?} in that order, found them at {at:?}"
    );
}

#[tokio::test]
async fn the_first_publish_dates_a_post_and_later_saves_never_move_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // A draft carries no publish date.
    let id = create_post(
        &state,
        &cookie,
        post_save_body("story", serde_json::json!({})),
    )
    .await;
    assert_eq!(stored_date(&store, POST_TYPE, id).await, None);

    // Publishing it stamps the moment of publishing.
    let before = now_millis();
    save_post(
        &state,
        &cookie,
        id,
        post_save_body("story", serde_json::json!({ "status": "published" })),
    )
    .await;
    let stamped = stored_date(&store, POST_TYPE, id)
        .await
        .expect("an admin publish must date the post");
    assert!(
        (before..=now_millis()).contains(&stamped),
        "stamped {stamped} is not the publish moment"
    );

    // Pin a distinctive date; every later save must keep it.
    const ORIGINAL: i64 = 1_600_000_000_000;
    pin_date(&store, POST_TYPE, id, ORIGINAL).await;

    // Re-publish (a save that leaves it published) and an edit.
    let edit = serde_json::json!({ "status": "published", "title": "Edited title" });
    save_post(&state, &cookie, id, post_save_body("story", edit)).await;
    assert_eq!(stored_date(&store, POST_TYPE, id).await, Some(ORIGINAL));

    // Unpublish, then publish again: still the original date (WordPress behaviour).
    save_post(
        &state,
        &cookie,
        id,
        post_save_body("story", serde_json::json!({})),
    )
    .await;
    assert_eq!(stored_date(&store, POST_TYPE, id).await, Some(ORIGINAL));
    let republish = serde_json::json!({ "status": "published" });
    save_post(&state, &cookie, id, post_save_body("story", republish)).await;
    assert_eq!(stored_date(&store, POST_TYPE, id).await, Some(ORIGINAL));
}

#[tokio::test]
async fn creating_straight_into_published_dates_the_post_and_a_pending_one_is_undated() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let before = now_millis();
    let live = create_post(
        &state,
        &cookie,
        post_save_body("live", serde_json::json!({ "status": "published" })),
    )
    .await;
    let stamped = stored_date(&store, POST_TYPE, live)
        .await
        .expect("create-as-published must date the post");
    assert!((before..=now_millis()).contains(&stamped));

    let pending = create_post(
        &state,
        &cookie,
        post_save_body("waiting", serde_json::json!({ "status": "pending" })),
    )
    .await;
    assert_eq!(stored_date(&store, POST_TYPE, pending).await, None);
}

#[tokio::test]
async fn pages_are_dated_on_first_publish_and_keep_the_date() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let born_live = create_page(&state, &cookie, "about", None, "published").await;
    assert!(stored_date(&store, PAGE_TYPE, born_live).await.is_some());

    let id = create_page(&state, &cookie, "team", None, "draft").await;
    assert_eq!(stored_date(&store, PAGE_TYPE, id).await, None);
    let page_body = |status: &str| {
        serde_json::json!({
            "title": "Page team",
            "slug": "team",
            "status": status,
            "block_tree": one_paragraph("body"),
        })
    };
    let uri = format!("/admin/api/pages/{id}");
    let (code, resp) = req(&state, "PUT", &uri, &cookie, Some(page_body("published"))).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert!(stored_date(&store, PAGE_TYPE, id).await.is_some());

    const ORIGINAL: i64 = 1_600_000_000_000;
    pin_date(&store, PAGE_TYPE, id, ORIGINAL).await;
    let (code, resp) = req(&state, "PUT", &uri, &cookie, Some(page_body("published"))).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(stored_date(&store, PAGE_TYPE, id).await, Some(ORIGINAL));
}

/// The public listings follow the publish date, not creation order: a draft
/// created FIRST but published LAST leads the home page, its term archive and
/// both feeds, ahead of an imported post dated a day earlier (which, undated
/// admin posts, used to outrank everything). Its date is printed.
#[tokio::test]
async fn home_archive_and_feeds_order_by_publish_time() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let category = seed_taxonomy(&store, "category", true, true).await;
    let news = seed_term(&store, category, "news", "News", None).await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);
    let in_news = serde_json::json!({ "terms": [news.0] });

    // An imported post, dated (and created) a day ago.
    let imported = seed_post(&store, "imported", Status::Published).await;
    let a_day_ago = now_millis() - 86_400_000;
    pin_date(&store, POST_TYPE, imported.0, a_day_ago).await;
    let link = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: imported,
        field: "terms".to_owned(),
    };
    store
        .link(&link, news, HashMap::new())
        .await
        .expect("file the imported post under news");

    // `early` is created first, as a draft; `middle` is published next; then
    // `early` is published, so it is the most recently published post.
    let early = create_post(&state, &cookie, post_save_body("early", in_news.clone())).await;
    let mut middle_body = in_news.clone();
    middle_body["status"] = serde_json::json!("published");
    create_post(
        &state,
        &cookie,
        post_save_body("middle", middle_body.clone()),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    save_post(&state, &cookie, early, post_save_body("early", middle_body)).await;

    // Listings link each post as `href="/slug"` (MiniJinja escapes the `/`).
    let order = ["&#x2f;early\"", "&#x2f;middle\"", "&#x2f;imported\""];

    let (code, home) = public_get(&state, "/").await;
    assert_eq!(code, StatusCode::OK);
    assert_in_order(&home, &order, "the home page");

    let (code, archive) = public_get(&state, "/category/news").await;
    assert_eq!(code, StatusCode::OK, "{archive}");
    assert_in_order(&archive, &order, "the news archive");

    let (code, rss) = public_get(&state, "/feed.xml").await;
    assert_eq!(code, StatusCode::OK);
    assert_in_order(&rss, &["/early<", "/middle<", "/imported<"], "the RSS feed");

    let (code, atom) = public_get(&state, "/feed.atom").await;
    assert_eq!(code, StatusCode::OK);
    assert_in_order(
        &atom,
        &["/early\"", "/middle\"", "/imported\""],
        "the Atom feed",
    );
    // Atom's <published> comes ONLY from the publish date: every entry has one.
    assert_eq!(
        atom.matches("<published>").count(),
        3,
        "each Atom entry carries its publish date:\n{atom}"
    );

    // The admin-published post shows its date on the home page.
    let early_date = stored_date(&store, POST_TYPE, early)
        .await
        .expect("early is dated");
    let settings = state.settings.current();
    let dateline = ferropress_serve::datefmt::format_datetime(
        early_date,
        &settings.date_format,
        &settings.timezone,
    );
    assert!(
        home.contains(&format!("<b>{dateline}</b>")),
        "the home page must print {dateline:?} for the admin-published post:\n{home}"
    );
}
