//! The one form a redirect path is written in (`ferropress_core::redirects`): a path is
//! read as typed, stored, compared and listed in the escaped form, and a path sent back as
//! listed is the same path (issue #82). An escaped `?` or `#` stays in the path, so a
//! redirect to it is not a loop (issue #83). Rows stored before that form are read as the
//! decoded paths they hold, and rewritten in it when written.

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::redirects::{ESCAPED_PATHS_FIELD, MANUAL_FIELD, backfill_escaped_paths};

use super::*;

const API: &str = "/admin/api/redirects";

/// POST a redirect → (status, json).
async fn add(
    state: &AppState,
    cookie: &str,
    from: &str,
    to: &str,
) -> (StatusCode, serde_json::Value) {
    do_json(
        state,
        "POST",
        API,
        cookie,
        Some(serde_json::json!({ "from_path": from, "to_path": to })),
    )
    .await
}

/// PUT a whole redirect → (status, json).
async fn put(
    state: &AppState,
    cookie: &str,
    id: u64,
    from: &str,
    to: &str,
) -> (StatusCode, serde_json::Value) {
    do_json(
        state,
        "PUT",
        &format!("{API}/{id}"),
        cookie,
        Some(serde_json::json!({ "from_path": from, "to_path": to, "status_code": 302 })),
    )
    .await
}

/// The list as `(id, from, to)`.
async fn listed(state: &AppState, cookie: &str) -> Vec<(u64, String, String)> {
    let (code, json) = do_json(state, "GET", API, cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{json}");
    json["redirects"]
        .as_array()
        .expect("redirects")
        .iter()
        .map(|r| {
            (
                r["id"].as_u64().unwrap(),
                r["from_path"].as_str().unwrap().to_owned(),
                r["to_path"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// A row written straight into the store as releases before the escaped form wrote them:
/// the decoded paths, no form field.
async fn seed_decoded(store: &Arc<dyn RhypeStore>, from: &str, to: &str, manual: bool) -> u64 {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("from_path".to_owned(), Value::String(from.to_owned()));
    fields.insert("to_path".to_owned(), Value::String(to.to_owned()));
    fields.insert("status_code".to_owned(), Value::U32(301));
    fields.insert(MANUAL_FIELD.to_owned(), Value::Bool(manual));
    store
        .create(&TypeName::from(REDIRECT_TYPE), fields)
        .await
        .expect("seed")
        .0
}

/// A row's stored `(from_path, to_path, escaped_paths)`.
async fn stored(store: &Arc<dyn RhypeStore>, id: u64) -> (String, String, Option<bool>) {
    let row = store
        .get(&TypeName::from(REDIRECT_TYPE), ObjectId(id))
        .await
        .expect("get");
    let s = |k: &str| match row.get(k) {
        Some(Value::String(v)) => v.clone(),
        _ => String::new(),
    };
    let escaped = match row.get(ESCAPED_PATHS_FIELD) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    (s("from_path"), s("to_path"), escaped)
}

#[tokio::test]
async fn a_path_with_spaces_saves_unchanged_as_listed() {
    // Issue #82: the row is listed escaped, and the form sends back what it was shown.
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, json) = add(&state, &cookie, "/my%20old%20page/", "/new%20home?x=1").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    assert_eq!(json["redirect"]["from_path"], "/my%20old%20page");
    assert_eq!(json["redirect"]["to_path"], "/new%20home?x=1");
    let id = json["redirect"]["id"].as_u64().unwrap();
    let (_, from, to) = listed(&state, &cookie).await.remove(0);
    let (code, json) = put(&state, &cookie, id, &from, &to).await;
    assert_eq!(code, StatusCode::OK, "saved as listed: {json}");
    assert_eq!(
        listed(&state, &cookie).await,
        vec![(
            id,
            "/my%20old%20page".to_owned(),
            "/new%20home?x=1".to_owned()
        )]
    );
    assert_eq!(
        stored(&store, id).await,
        (
            "/my%20old%20page".to_owned(),
            "/new%20home?x=1".to_owned(),
            Some(true)
        )
    );
    // A literal space is still refused, as typed.
    let (code, json) = add(&state, &cookie, "/my old page", "/new").await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{json}");
}

#[tokio::test]
async fn an_escaped_percent_is_decoded_once_and_kept() {
    // Issue #82: `/a%2541` is the literal path `/a%41`, never `/aA`.
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, json) = add(&state, &cookie, "/a%2541", "/b%2541").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    let id = json["redirect"]["id"].as_u64().unwrap();
    assert_eq!(json["redirect"]["from_path"], "/a%2541");
    assert_eq!(json["redirect"]["to_path"], "/b%2541");
    let (code, json) = put(&state, &cookie, id, "/a%2541", "/b%2541").await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(json["redirect"]["from_path"], "/a%2541");
    // `/aA` is another path, free to take; `/a%2541` is taken however it is cased.
    let (code, json) = add(&state, &cookie, "/aA", "/c").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    let (code, json) = add(&state, &cookie, "/a%2541/", "/d").await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    // Unicode is written as itself, however it was typed.
    let (code, json) = add(&state, &cookie, "/caf%C3%A9/", "/th\u{e9}").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    assert_eq!(json["redirect"]["from_path"], "/caf\u{e9}");
    let (code, json) = add(&state, &cookie, "/caf\u{e9}", "/x").await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
}

#[tokio::test]
async fn an_escaped_question_mark_or_hash_is_part_of_the_path() {
    // Issue #83: `/x` → `/x%3Fy` points at the path `/x?y`, so it is no loop; a redirect
    // back from that path is one, however its escape is written.
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, json) = add(&state, &cookie, "/x", "/x%3Fy").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    let id = json["redirect"]["id"].as_u64().unwrap();
    assert_eq!(json["redirect"]["to_path"], "/x%3Fy");
    assert_eq!(
        stored(&store, id).await,
        ("/x".to_owned(), "/x%3Fy".to_owned(), Some(true))
    );
    for back in ["/x%3Fy", "/x%3fy/"] {
        let (code, json) = add(&state, &cookie, back, "/x").await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{back}: {json}");
        assert_eq!(json["field"], "to_path", "{json}");
    }
    // A real query on the source's own path is the source itself: a loop.
    let (code, json) = add(&state, &cookie, "/q", "/q?y").await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{json}");
    // `#` the same way.
    let (code, json) = add(&state, &cookie, "/h", "/h%23y#top").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    assert_eq!(json["redirect"]["to_path"], "/h%23y#top");
}

#[tokio::test]
async fn a_loop_is_found_whichever_way_its_paths_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, json) = add(&state, &cookie, "/caf\u{e9}", "/my%20page").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    for back in ["/caf%C3%A9", "/caf%c3%a9/", "/caf\u{e9}"] {
        let (code, json) = add(&state, &cookie, "/my%20page/", back).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{back}: {json}");
        assert_eq!(json["field"], "to_path", "{json}");
    }
}

#[tokio::test]
async fn a_row_stored_decoded_is_read_listed_and_rewritten_as_the_path_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    // The literal path `/a%41`, to the path `/my old page` with a query.
    let id = seed_decoded(&store, "/a%41", "/my old page?q=%41", true).await;
    assert_eq!(
        listed(&state, &cookie).await,
        vec![(
            id,
            "/a%2541".to_owned(),
            "/my%20old%20page?q=%41".to_owned()
        )]
    );
    // It holds `/a%2541`, not `/aA`.
    let (code, json) = add(&state, &cookie, "/a%2541", "/z").await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    let (code, json) = add(&state, &cookie, "/aA", "/z").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    // Saved back as listed, it is the same paths, now in the escaped form.
    let (_, from, to) = listed(&state, &cookie)
        .await
        .into_iter()
        .find(|r| r.0 == id)
        .unwrap();
    let (code, json) = put(&state, &cookie, id, &from, &to).await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(
        stored(&store, id).await,
        (
            "/a%2541".to_owned(),
            "/my%20old%20page?q=%41".to_owned(),
            Some(true)
        )
    );
}

#[tokio::test]
async fn the_backfill_rewrites_each_decoded_row_once() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _state) = boot(dir.path());
    let literal = seed_decoded(&store, "/a%41", "/b?x=1", false).await;
    let spaced = seed_decoded(&store, "/my old page", "/caf\u{e9}#top", true).await;
    let plain = seed_decoded(&store, "/old", "https://x.test/a%20b", false).await;
    let report = backfill_escaped_paths(store.as_ref())
        .await
        .expect("backfill");
    assert_eq!((report.scanned, report.updated, report.clashed), (3, 3, 0));
    assert_eq!(
        stored(&store, literal).await,
        ("/a%2541".to_owned(), "/b?x=1".to_owned(), Some(true))
    );
    assert_eq!(
        stored(&store, spaced).await,
        (
            "/my%20old%20page".to_owned(),
            "/caf\u{e9}#top".to_owned(),
            Some(true)
        )
    );
    assert_eq!(
        stored(&store, plain).await,
        (
            "/old".to_owned(),
            "https://x.test/a%20b".to_owned(),
            Some(true)
        )
    );
    // A second run finds nothing to do, and so never escapes a `%` twice.
    let again = backfill_escaped_paths(store.as_ref())
        .await
        .expect("backfill");
    assert_eq!((again.scanned, again.updated), (0, 0));
    assert_eq!(stored(&store, literal).await.0, "/a%2541");
}

#[tokio::test]
async fn a_move_finds_redirects_by_the_escaped_form_of_its_paths() {
    // A slug may hold `%` and `?`: the automatic redirect, the repoint and the manual-row
    // check all compare the escaped form, rows stored decoded included.
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let page = create_page(&state, &cookie, "100%", None, "published").await;
    let old_style = seed_decoded(&store, "/promo", "/100%", true).await;
    let (code, json) = add(&state, &cookie, "/promo2", "/100%25?x=1").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    let (code, json) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{page}"),
        &cookie,
        Some(serde_json::json!({
            "title": "Full",
            "slug": "full",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "rename: {json}");
    let rows: Vec<(String, String)> = listed(&state, &cookie)
        .await
        .into_iter()
        .map(|(_, f, t)| (f, t))
        .collect();
    let row = |f: &str, t: &str| (f.to_owned(), t.to_owned());
    assert_eq!(
        rows,
        vec![
            row("/100%25", "/full"),
            row("/promo", "/full"),
            row("/promo2", "/full?x=1"),
        ]
    );
    assert_eq!(
        stored(&store, old_style).await,
        ("/promo".to_owned(), "/full".to_owned(), Some(true)),
        "rewritten whole, in the escaped form"
    );

    // An administrator's redirect from `/q%3F` (the path `/q?`) keeps a page off `q?`,
    // and one stored decoded (`/r?`) keeps a page off `r?`.
    let (code, json) = add(&state, &cookie, "/q%3F", "/full").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    seed_decoded(&store, "/r?", "/full", true).await;
    for slug in ["q?", "r?"] {
        let (code, json) = req(
            &state,
            "POST",
            "/admin/api/pages",
            &cookie,
            Some(serde_json::json!({
                "title": "Taken",
                "slug": slug,
                "status": "draft",
                "block_tree": one_paragraph("body"),
                "parent": null,
            })),
        )
        .await;
        assert_eq!(code, StatusCode::CONFLICT, "{slug}: {json}");
    }
}
