//! The Redirects API over HTTP: Administrator-only; create/list/update/delete; every
//! validation rule answering its status and naming its field; the automatic moved-page
//! rows listed and deletable.

use super::*;

const PW: &str = "hunter2hunter2";
const API: &str = "/admin/api/redirects";

fn body(from: &str, to: &str, status: Option<u32>) -> Option<serde_json::Value> {
    let mut b = serde_json::json!({ "from_path": from, "to_path": to });
    if let Some(s) = status {
        b["status_code"] = serde_json::json!(s);
    }
    Some(b)
}

/// POST a redirect → (status, json).
async fn add(
    state: &AppState,
    cookie: &str,
    from: &str,
    to: &str,
    status: Option<u32>,
) -> (StatusCode, serde_json::Value) {
    do_json(state, "POST", API, cookie, body(from, to, status)).await
}

/// POST a redirect that must succeed; returns its id.
async fn add_ok(state: &AppState, cookie: &str, from: &str, to: &str) -> u64 {
    let (code, json) = add(state, cookie, from, to, None).await;
    assert_eq!(code, StatusCode::CREATED, "{from} → {to}: {json}");
    json["redirect"]["id"].as_u64().expect("id")
}

/// Assert a rejection: its status and the field it names.
fn assert_rejected(got: (StatusCode, serde_json::Value), status: StatusCode, field: &str) {
    assert_eq!(got.0, status, "{}", got.1);
    assert_eq!(got.1["field"], field, "{}", got.1);
    assert!(got.1["error"].as_str().is_some_and(|m| !m.is_empty()));
}

/// The list as `(from, to, status)` triples.
async fn listed(state: &AppState, cookie: &str) -> Vec<(String, String, u64)> {
    let (code, json) = do_json(state, "GET", API, cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{json}");
    json["redirects"]
        .as_array()
        .expect("redirects array")
        .iter()
        .map(|r| {
            (
                r["from_path"].as_str().unwrap().to_owned(),
                r["to_path"].as_str().unwrap().to_owned(),
                r["status_code"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn every_redirects_endpoint_is_administrator_only() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;
    let id = add_ok(&state, &admin, "/old", "/new").await;
    seed_user(&store, "ed", PW, "editor").await;
    let editor = login_cookie(&state, "ed").await;
    let calls = [
        ("GET", API.to_owned(), None),
        ("POST", API.to_owned(), body("/x", "/y", None)),
        ("PUT", format!("{API}/{id}"), body("/x", "/y", None)),
        ("DELETE", format!("{API}/{id}"), None),
    ];
    for (method, uri, b) in calls {
        let (anon, _) = do_json(&state, method, &uri, "", b.clone()).await;
        assert_eq!(anon, StatusCode::UNAUTHORIZED, "{method} {uri} signed out");
        let (ed, _) = do_json(&state, method, &uri, &editor, b).await;
        assert_eq!(ed, StatusCode::FORBIDDEN, "{method} {uri} as an editor");
    }
    assert_eq!(listed(&state, &admin).await.len(), 1, "nothing changed");
}

#[tokio::test]
async fn create_stores_the_canonical_form_and_lists_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, json) = add(&state, &cookie, " /wp/sms-opt-in/ ", "/sms/", None).await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    assert_eq!(json["redirect"]["from_path"], "/wp/sms-opt-in");
    assert_eq!(json["redirect"]["to_path"], "/sms");
    assert_eq!(json["redirect"]["status_code"], 301, "default status");

    for (from, to, status) in [
        ("/a", "/b?ref=old#top", 302),
        ("/c", "https://Example.com/x", 307),
        ("/caf%C3%A9", "/", 308),
    ] {
        let (code, json) = add(&state, &cookie, from, to, Some(status)).await;
        assert_eq!(code, StatusCode::CREATED, "{from}: {json}");
    }
    assert_eq!(
        listed(&state, &cookie).await,
        vec![
            ("/a".to_owned(), "/b?ref=old#top".to_owned(), 302),
            ("/c".to_owned(), "https://example.com/x".to_owned(), 307),
            ("/café".to_owned(), "/".to_owned(), 308),
            ("/wp/sms-opt-in".to_owned(), "/sms".to_owned(), 301),
        ]
    );
}

#[tokio::test]
async fn each_field_rule_is_a_400_naming_its_field() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    for bad_from in [
        "",
        "old",
        "/",
        "//evil.test/x",
        "https://x.test/old",
        "/a?b=1",
        "/a#b",
        "/a b",
        "/a//b",
        "/../a",
    ] {
        let got = add(&state, &cookie, bad_from, "/new", None).await;
        assert_rejected(got, StatusCode::BAD_REQUEST, "from_path");
    }
    for bad_to in [
        "",
        "new",
        "//evil.test/x",
        "javascript:alert(1)",
        "ftp://x.test/",
        "/a b",
        "/a/../b",
    ] {
        let got = add(&state, &cookie, "/old", bad_to, None).await;
        assert_rejected(got, StatusCode::BAD_REQUEST, "to_path");
    }
    for bad_status in [200, 303, 404] {
        let got = add(&state, &cookie, "/old", "/new", Some(bad_status)).await;
        assert_rejected(got, StatusCode::BAD_REQUEST, "status_code");
    }
    // A body that isn't the shape at all is the admin's usual 400.
    let (code, _) = do_json(&state, "POST", API, &cookie, Some(serde_json::json!({}))).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(listed(&state, &cookie).await.is_empty(), "nothing stored");
}

#[tokio::test]
async fn a_second_redirect_from_the_same_path_is_a_409_never_an_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    add_ok(&state, &cookie, "/old", "/new").await;
    // Same path, spelled with a trailing slash and an escape-free alias.
    for dup in ["/old", "/old/"] {
        let got = add(&state, &cookie, dup, "/elsewhere", None).await;
        assert_rejected(got, StatusCode::CONFLICT, "from_path");
    }
    assert_eq!(
        listed(&state, &cookie).await,
        vec![("/old".to_owned(), "/new".to_owned(), 301)]
    );
}

#[tokio::test]
async fn loops_are_refused_on_create_and_on_update() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;

    let got = add(&state, &cookie, "/a", "/a/", None).await;
    assert_rejected(got, StatusCode::BAD_REQUEST, "to_path");
    let got = add(&state, &cookie, "/a", "/a?x=1", None).await;
    assert_rejected(got, StatusCode::BAD_REQUEST, "to_path");

    add_ok(&state, &cookie, "/a", "/b").await;
    let b = add_ok(&state, &cookie, "/b", "/c").await;
    let got = add(&state, &cookie, "/c", "/a", None).await;
    assert_rejected(got, StatusCode::BAD_REQUEST, "to_path");

    // Editing /b → /c into /b → /a closes a loop too.
    let got = do_json(
        &state,
        "PUT",
        &format!("{API}/{b}"),
        &cookie,
        body("/b", "/a", None),
    )
    .await;
    assert_rejected(got, StatusCode::BAD_REQUEST, "to_path");
    // An off-site end is no loop, and a row never clashes with itself.
    let (code, json) = do_json(
        &state,
        "PUT",
        &format!("{API}/{b}"),
        &cookie,
        body("/b", "https://x.test/a", Some(308)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(json["redirect"]["to_path"], "https://x.test/a");
    assert_eq!(json["redirect"]["status_code"], 308);
}

#[tokio::test]
async fn paths_the_site_answers_itself_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    for routed in [
        "/feed.xml",
        "/robots.txt",
        "/sitemap.xml",
        "/sitemap-2.xml",
        "/media/abc",
        "/admin",
        "/admin/anything",
        "/api/search",
        "/_fp/admin/x.js",
        "/healthz",
        "/readyz",
    ] {
        let got = add(&state, &cookie, routed, "/new", None).await;
        assert_rejected(got, StatusCode::BAD_REQUEST, "from_path");
    }
    // WordPress's old feed URL is an ordinary path: redirecting it is the point.
    add_ok(&state, &cookie, "/feed/", "/feed.xml").await;
}

#[tokio::test]
async fn a_path_content_uses_is_a_409_published_or_not() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    seed_post(&store, "hello", Status::Published).await;
    seed_post(&store, "draft-post", Status::Draft).await;
    let about = create_page(&state, &cookie, "about", None, "published").await;
    create_page(&state, &cookie, "team", Some(about), "draft").await;
    for taken in ["/hello", "/hello/", "/draft-post", "/about", "/about/team"] {
        let got = add(&state, &cookie, taken, "/elsewhere", None).await;
        assert_rejected(got, StatusCode::CONFLICT, "from_path");
    }
    // Pointing AT content is the normal case.
    add_ok(&state, &cookie, "/old-about", "/about").await;
}

#[tokio::test]
async fn the_front_page_listing_and_live_archives_win_over_a_redirect() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let cat = seed_taxonomy(&store, "category", true, true).await;
    seed_term(&store, cat, "news", "News", None).await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);
    for owned in ["/page/2", "/category/news", "/category/news/page/3"] {
        let got = add(&state, &cookie, owned, "/elsewhere", None).await;
        assert_rejected(got, StatusCode::CONFLICT, "from_path");
    }
}

#[tokio::test]
async fn update_changes_every_field_and_keeps_the_rules() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let a = add_ok(&state, &cookie, "/a", "/x").await;
    add_ok(&state, &cookie, "/b", "/x").await;
    seed_post(&store, "live", Status::Published).await;

    let (code, json) = do_json(
        &state,
        "PUT",
        &format!("{API}/{a}"),
        &cookie,
        body("/a2/", "/y", Some(302)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(json["redirect"]["id"], a);

    let put = |from: &'static str| {
        let state = state.clone();
        let cookie = cookie.clone();
        async move {
            do_json(
                &state,
                "PUT",
                &format!("{API}/{a}"),
                &cookie,
                body(from, "/y", None),
            )
            .await
        }
    };
    assert_rejected(put("/b").await, StatusCode::CONFLICT, "from_path");
    assert_rejected(put("/live").await, StatusCode::CONFLICT, "from_path");
    assert_rejected(put("/feed.xml").await, StatusCode::BAD_REQUEST, "from_path");
    assert_eq!(
        listed(&state, &cookie).await,
        vec![
            ("/a2".to_owned(), "/y".to_owned(), 302),
            ("/b".to_owned(), "/x".to_owned(), 301),
        ]
    );

    let (code, _) = do_json(
        &state,
        "PUT",
        &format!("{API}/999999"),
        &cookie,
        body("/q", "/r", None),
    )
    .await;
    assert_eq!(code, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_moved_pages_automatic_redirect_is_listed_and_deletable() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let about = create_page(&state, &cookie, "about", None, "published").await;
    let (code, json) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{about}"),
        &cookie,
        Some(serde_json::json!({
            "title": "Company",
            "slug": "company",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "rename: {json}");

    let (code, json) = do_json(&state, "GET", API, &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    let rows = json["redirects"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{json}");
    assert_eq!(rows[0]["from_path"], "/about");
    assert_eq!(rows[0]["to_path"], "/company");
    let id = rows[0]["id"].as_u64().unwrap();

    let (code, _) = do_json(&state, "DELETE", &format!("{API}/{id}"), &cookie, None).await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    assert!(listed(&state, &cookie).await.is_empty());
    assert!(all_redirects(&store).await.is_empty());
    let (code, _) = do_json(&state, "DELETE", &format!("{API}/{id}"), &cookie, None).await;
    assert_eq!(code, StatusCode::NOT_FOUND, "already gone");
}

#[tokio::test]
async fn a_move_repoints_redirects_to_the_old_path_keeping_query_and_fragment() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let old = create_page(&state, &cookie, "old", None, "published").await;
    add_ok(&state, &cookie, "/promo", "/old?x=1#top").await;
    add_ok(&state, &cookie, "/promo2", "/old/").await;
    add_ok(&state, &cookie, "/other", "/older?y=1").await;
    add_ok(&state, &cookie, "/away", "https://x.test/old").await;

    let (code, json) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{old}"),
        &cookie,
        Some(serde_json::json!({
            "title": "New",
            "slug": "new",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "rename: {json}");

    let (_, json) = do_json(&state, "GET", API, &cookie, None).await;
    let rows: Vec<(String, String, String)> = json["redirects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let s = |k: &str| r[k].as_str().unwrap().to_owned();
            (s("from_path"), s("to_path"), s("origin"))
        })
        .collect();
    let row = |f: &str, t: &str, o: &str| (f.to_owned(), t.to_owned(), o.to_owned());
    assert_eq!(
        rows,
        vec![
            row("/away", "https://x.test/old", "manual"),
            row("/old", "/new", "auto"),
            row("/other", "/older?y=1", "manual"),
            row("/promo", "/new?x=1#top", "manual"),
            row("/promo2", "/new", "manual"),
        ]
    );
}
