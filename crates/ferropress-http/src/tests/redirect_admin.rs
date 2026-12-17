//! Redirects a site owner manages through the admin API, end to end: a created redirect
//! serves its status and `Location` on the public site, an edit changes both, and a deleted
//! one stops — through the live site's real regen loop, which reloads the redirect table off
//! the change feed. Also: every path the router claims really is answered before the
//! redirect table, so the API is right to refuse a redirect from it.

use std::time::Duration;

use super::live_site::boot_live;
use super::redirects::seed_redirect;
use super::*;

/// GET `path` until its (status, `Location`) is `want`; panics with the last answer after a
/// bounded wait. The regen loop applies a write asynchronously, so the first read after an
/// admin write may still see the previous table.
pub(super) async fn until_answers(
    site: &super::live_site::LiveSite,
    path: &str,
    want: (StatusCode, Option<&str>),
) {
    let mut last = None;
    for _ in 0..4000 {
        let (status, location, _) = site.visit(path).await;
        if (status, location.as_deref()) == want {
            return;
        }
        last = Some((status, location));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("GET {path}: wanted {want:?}, last answer {last:?}");
}

#[tokio::test]
async fn a_managed_redirect_serves_changes_and_stops_on_the_public_site() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("owner").await;

    // Before: an ordinary 404.
    let (status, _, _) = site.visit("/wp/sms-opt-in/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (code, json) = site
        .admin(
            "POST",
            "/admin/api/redirects",
            &cookie,
            serde_json::json!({ "from_path": "/wp/sms-opt-in/", "to_path": "/sms-opt-in" }),
        )
        .await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    let id = json["redirect"]["id"].as_u64().expect("id");
    // With or without the trailing slash the browser sent.
    until_answers(
        &site,
        "/wp/sms-opt-in/",
        (StatusCode::MOVED_PERMANENTLY, Some("/sms-opt-in")),
    )
    .await;
    until_answers(
        &site,
        "/wp/sms-opt-in",
        (StatusCode::MOVED_PERMANENTLY, Some("/sms-opt-in")),
    )
    .await;

    // Edit: a temporary redirect to another site.
    let (code, json) = site
        .admin(
            "PUT",
            &format!("/admin/api/redirects/{id}"),
            &cookie,
            serde_json::json!({
                "from_path": "/wp/sms-opt-in",
                "to_path": "https://example.com/opt-in?src=old",
                "status_code": 307,
            }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    until_answers(
        &site,
        "/wp/sms-opt-in",
        (
            StatusCode::TEMPORARY_REDIRECT,
            Some("https://example.com/opt-in?src=old"),
        ),
    )
    .await;

    // Delete: the path is an ordinary 404 again.
    let (code, _) = site
        .admin(
            "DELETE",
            &format!("/admin/api/redirects/{id}"),
            &cookie,
            serde_json::Value::Null,
        )
        .await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    until_answers(&site, "/wp/sms-opt-in", (StatusCode::NOT_FOUND, None)).await;
}

#[tokio::test]
async fn a_non_ascii_redirect_matches_the_encoded_request_and_answers_encoded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let (code, json) = site
        .admin(
            "POST",
            "/admin/api/redirects",
            &cookie,
            serde_json::json!({ "from_path": "/café", "to_path": "/thé", "status_code": 308 }),
        )
        .await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    until_answers(
        &site,
        "/caf%C3%A9",
        (StatusCode::PERMANENT_REDIRECT, Some("/th%C3%A9")),
    )
    .await;
}

/// A source is decoded once, when it is typed, and never again: `/a%2541` (the literal path
/// `/a%41`) is stored as `/a%2541`, answers the request a browser sends for it (`/a%2541`),
/// and is a different source from `/aA` (which a second decode would have made it).
#[tokio::test]
async fn an_escaped_percent_in_a_source_is_decoded_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let add = |from: &'static str, to: &'static str| {
        let cookie = cookie.clone();
        let site = &site;
        async move {
            site.admin(
                "POST",
                "/admin/api/redirects",
                &cookie,
                serde_json::json!({ "from_path": from, "to_path": to }),
            )
            .await
        }
    };
    let (code, json) = add("/a%2541", "/x").await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    assert_eq!(json["redirect"]["from_path"], "/a%2541");
    until_answers(
        &site,
        "/a%2541",
        (StatusCode::MOVED_PERMANENTLY, Some("/x")),
    )
    .await;
    let (status, _, _) = site.visit("/aA").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "/aA is not that source");

    let (code, json) = add("/aA", "/y").await;
    assert_eq!(code, StatusCode::CREATED, "no clash with /a%2541: {json}");
    until_answers(&site, "/aA", (StatusCode::MOVED_PERMANENTLY, Some("/y"))).await;
    until_answers(
        &site,
        "/a%2541",
        (StatusCode::MOVED_PERMANENTLY, Some("/x")),
    )
    .await;
}

/// Issues #82 and #83 on the live site: a source with spaces, sent as the admin SPA sends it,
/// answers its encoded request; and `/x` → `/x%3Fy` sends the browser to the path `/x?y`
/// (`Location: /x%3Fy`), which is not `/x`, so it doesn't come back round.
#[tokio::test]
async fn spaces_and_an_escaped_question_mark_are_served_as_their_paths() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    for (from, to) in [("/my%20old%20page", "/new"), ("/x", "/x%3Fy")] {
        let (code, json) = site
            .admin(
                "POST",
                "/admin/api/redirects",
                &cookie,
                serde_json::json!({ "from_path": from, "to_path": to }),
            )
            .await;
        assert_eq!(code, StatusCode::CREATED, "{from}: {json}");
    }
    until_answers(
        &site,
        "/my%20old%20page",
        (StatusCode::MOVED_PERMANENTLY, Some("/new")),
    )
    .await;
    until_answers(&site, "/x", (StatusCode::MOVED_PERMANENTLY, Some("/x%3Fy"))).await;
    let (status, location, _) = site.visit("/x%3Fy").await;
    assert_eq!(
        (status, location),
        (StatusCode::NOT_FOUND, None),
        "the destination is its own path, not /x again"
    );
}

/// Every route in the router's table ([`crate::route_paths::PublicRoute::ALL`]), plus the API
/// namespaces, never reaches the redirect table: a row written around the API (straight into
/// the store) at each one is ignored, and `is_routed` claims each, so the API refuses it.
/// (`/admin` and `/_fp` are reserved namespaces, routed only when a bundle is configured, so
/// they are not part of this check.)
#[tokio::test]
async fn every_claimed_path_is_answered_before_the_redirect_table() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    // A concrete path for each pattern: its `{param}` filled with one segment.
    let mut claimed: Vec<String> = crate::route_paths::PublicRoute::ALL
        .iter()
        .map(|route| {
            let pattern = route.pattern();
            match pattern.split_once('{') {
                Some((prefix, rest)) => {
                    let suffix = rest.split_once('}').expect("a closed param").1;
                    format!("{prefix}1.xml{suffix}")
                }
                None => pattern.into_owned(),
            }
        })
        .collect();
    claimed.extend(["/api/anything", "/admin/api/posts"].map(str::to_owned));
    for path in &claimed {
        assert!(crate::route_paths::is_routed(path), "{path}");
        seed_redirect(&store, path, "/elsewhere").await;
    }
    let state = state.with_redirects(ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    ));
    for path in &claimed {
        let response = router(state.clone())
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_ne!(
            response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok()),
            Some("/elsewhere"),
            "{path} reached the redirect table"
        );
    }
}
