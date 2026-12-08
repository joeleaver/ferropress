//! The theme preview, driven through the real router against the bundled example theme
//! checked in as a file theme: the admin's preview page mints a token and frames it; the
//! frame renders the draft (as it is at each request) or a revision (whatever live has
//! become); only an Administrator's live token gets anything; and every frame response is
//! sandboxed into an opaque origin that holds no session.

use axum::http::HeaderMap;
use ferropress_auth::preview_token::PreviewTarget;

use super::themes_api::{Site, THEME, TITLE_LINE};
use super::*;
use crate::admin::themes::preview_page::FRAME_SANDBOX;
use crate::admin::themes::service;
use crate::admin::{AdminError, session};
use crate::theme_preview::{PREVIEW_CSP, THEME_PREVIEW_MOUNT};

/// A GET through the router, with `cookie` if given: (status, headers, body text).
async fn get(state: &AppState, uri: &str, cookie: Option<&str>) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder().uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// The value of attribute `name` on the first `<tag` in `html`, unescaped.
fn attribute(html: &str, tag: &str, name: &str) -> String {
    let start = html
        .find(&format!("<{tag}"))
        .unwrap_or_else(|| panic!("no <{tag}> in {html}"));
    let element = &html[start..start + html[start..].find('>').unwrap()];
    let key = format!(" {name}=\"");
    let from = element
        .find(&key)
        .unwrap_or_else(|| panic!("no {name} on {element}"))
        + key.len();
    let value = &element[from..from + element[from..].find('"').unwrap()];
    value.replace("&amp;", "&").replace("&quot;", "\"")
}

/// Open the admin's preview page at `query` (e.g. `?rev=2`) and answer the frame's URL.
async fn open_preview(site: &Site, query: &str) -> String {
    let (status, headers, html) = get(
        &site.state,
        &format!("/admin/theme-preview/{THEME}{query}"),
        Some(&site.cookie),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        headers[header::CONTENT_SECURITY_POLICY],
        "frame-ancestors 'none'"
    );
    attribute(&html, "iframe", "src")
}

/// The frame's page at `frame`, which must render (200) with what the token shows.
async fn frame_page(site: &Site, frame: &str) -> String {
    let (status, headers, html) = get(&site.state, frame, None).await;
    assert_eq!(status, StatusCode::OK, "{frame}: {html}");
    assert_sandboxed(&headers);
    html
}

/// Every frame response confines what it serves to an opaque origin (module docs).
fn assert_sandboxed(headers: &HeaderMap) {
    let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert_eq!(csp, PREVIEW_CSP);
    assert!(csp.starts_with("sandbox "), "{csp}");
    assert!(!csp.contains("allow-same-origin"), "{csp}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
}

/// The `<title>` line a test writes into `base.html`.
fn titled(text: &str) -> String {
    format!("<title>{text}</title>")
}

#[tokio::test]
async fn a_draft_token_shows_each_draft_write_until_the_draft_is_published() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;

    let version = site
        .write_base(0, &site.base_with_title(&titled("Draft one")).await)
        .await;
    let frame = open_preview(&site, "").await;
    assert!(
        frame.starts_with(&format!("{THEME_PREVIEW_MOUNT}/")),
        "{frame}"
    );
    assert!(
        frame_page(&site, &frame)
            .await
            .contains(&titled("Draft one"))
    );

    // The same token, after another save: the frame shows the draft as it is now.
    let version = site
        .write_base(version, &site.base_with_title(&titled("Draft two")).await)
        .await;
    let html = frame_page(&site, &frame).await;
    assert!(html.contains(&titled("Draft two")), "{html}");
    // Its asset URLs are under the token, and load (with CORS, for an opaque origin).
    let stylesheet = attribute(
        &html[html.find(r#"<link rel="stylesheet""#).unwrap()..],
        "link",
        "href",
    );
    assert!(
        stylesheet.starts_with(&format!("{frame}_assets/")),
        "{stylesheet}"
    );
    let (status, headers, css) = get(&site.state, &stylesheet, None).await;
    assert_eq!(status, StatusCode::OK, "{css}");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/css"),
        "{headers:?}"
    );
    assert_sandboxed(&headers);

    // Published: the draft is gone, and the frame says so.
    let (status, published) = site.publish(version, "Draft two").await;
    assert_eq!(status, StatusCode::OK, "{published}");
    let (status, headers, html) = get(&site.state, &frame, None).await;
    assert_eq!(status, StatusCode::GONE, "{html}");
    assert!(html.contains("published or discarded"), "{html}");
    assert_sandboxed(&headers);
}

/// However a template writes an asset URL (escaped as HTML, its `/` encoded by hand with
/// `|replace`, upper-cased), the frame's page holds exactly what the token's own URL gives
/// there: the tree is compiled once for every token, and each render's `asset_url` gives that
/// response's real URLs, with nothing substituted in the page afterwards.
#[tokio::test]
async fn an_asset_url_is_exact_however_a_template_transforms_it() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let probes = "<title>Probes</title>\n<template id=\"probes\">\
        R[{{ asset_url('css/site.css')|replace('/', '%2F') }}]\
        E[{{ (asset_url('css/site.css') ~ '')|e }}]\
        U[{{ asset_url('css/site.css')|upper }}]</template>";
    site.write_base(0, &site.base_with_title(probes).await)
        .await;
    let frame = open_preview(&site, "").await;
    let html = frame_page(&site, &frame).await;
    let url = attribute(
        &html[html.find(r#"<link rel="stylesheet""#).unwrap()..],
        "link",
        "href",
    );
    assert!(url.starts_with(&format!("{frame}_assets/")), "{url}");
    assert!(
        html.contains(&format!("R[{}]", url.replace('/', "%2F"))),
        "{html}"
    );
    // HTML escaping writes every `/` as `&#x2f;`, the prefix's included (`|upper`'s result is
    // escaped too).
    assert!(
        html.contains(&format!("E[{}]", url.replace('/', "&#x2f;"))),
        "{html}"
    );
    assert!(
        html.contains(&format!("U[{}]", url.to_uppercase().replace('/', "&#x2f;"))),
        "{html}"
    );
}

#[tokio::test]
async fn a_revision_token_shows_that_revision_after_live_moved_on() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;

    // The folder's base.html, retitled (base_with_title reads live, which moves).
    let original = site.base_with_title(TITLE_LINE).await;
    let retitled = |text: &str| original.replace(TITLE_LINE, &titled(text));
    let version = site.write_base(0, &retitled("Second")).await;
    assert_eq!(site.publish(version, "Second").await.1["number"], 2);
    let second = open_preview(&site, "?rev=2").await;
    let first = open_preview(&site, "?rev=1&path=/no-such-page").await;

    let version = site.write_base(0, &retitled("Third")).await;
    assert_eq!(site.publish(version, "Third").await.1["number"], 3);

    // Live is revision 3 now; the tokens still show 2 and 1.
    let html = frame_page(&site, &second).await;
    assert!(html.contains(&titled("Second")), "{html}");
    assert!(!html.contains("Third"), "{html}");
    let (status, headers, html) = get(&site.state, &first, None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "an unknown path is the theme's 404"
    );
    assert_sandboxed(&headers);
    assert!(html.contains("<title>"), "{html}");
    assert!(
        !html.contains("Second") && !html.contains("Third"),
        "{html}"
    );

    // A revision that does not exist is refused on the page, before any token.
    let (status, _, html) = get(
        &site.state,
        &format!("/admin/theme-preview/{THEME}?rev=9"),
        Some(&site.cookie),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{html}");
}

#[tokio::test]
async fn an_editor_is_refused_and_a_token_dies_with_its_users_session_or_role() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    seed_user(&site.store, "eddie", "hunter2hunter2", "editor").await;
    let editor_cookie = login_cookie(&site.state, "eddie").await;

    // The page: an Editor is refused; with no session, so is anyone.
    let page = format!("/admin/theme-preview/{THEME}");
    let (status, headers, html) = get(&site.state, &page, Some(&editor_cookie)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{html}");
    assert!(!html.contains("<iframe"), "{html}");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let (status, _, html) = get(&site.state, &page, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{html}");

    // The service: an Editor can neither mint a token nor preview.
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, editor_cookie.parse().unwrap());
    let editor = session::authenticate(&headers, &site.state).await.unwrap();
    assert!(matches!(
        service::preview::mint(&site.state, &editor, THEME, PreviewTarget::Draft).await,
        Err(AdminError::Forbidden)
    ));
    assert!(matches!(
        service::preview_theme(&site.state, &editor, THEME, "/", None).await,
        Err(AdminError::Forbidden)
    ));

    // An Administrator's token stops working once they are demoted to Editor...
    let frame = open_preview(&site, "?rev=1").await;
    frame_page(&site, &frame).await;
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, site.cookie.parse().unwrap());
    let admin = session::authenticate(&headers, &site.state).await.unwrap();
    let role = |role: &str| HashMap::from([("role".to_owned(), Value::String(role.to_owned()))]);
    let users = TypeName::from(USER_TYPE);
    site.store
        .update(&users, admin.id, role("editor"))
        .await
        .unwrap();
    let (status, headers, html) = get(&site.state, &frame, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{html}");
    assert_sandboxed(&headers);
    site.store
        .update(&users, admin.id, role("administrator"))
        .await
        .unwrap();
    frame_page(&site, &frame).await;

    // ...and once they log out.
    let (status, _) = send(&site.state, "POST", "/admin/api/logout", &site.cookie, None).await;
    assert!(status.is_success(), "{status}");
    let (status, _, html) = get(&site.state, &frame, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{html}");
}

#[tokio::test]
async fn the_frame_takes_only_its_token_and_is_sandboxed_without_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;

    // The page frames it with a `sandbox` attribute that never grants the admin's origin,
    // and the frame's own CSP sandboxes it even if framed without one.
    let (_, _, html) = get(
        &site.state,
        &format!("/admin/theme-preview/{THEME}?rev=1"),
        Some(&site.cookie),
    )
    .await;
    let sandbox = attribute(&html, "iframe", "sandbox");
    assert_eq!(sandbox, FRAME_SANDBOX);
    assert!(!sandbox.contains("allow-same-origin"), "{sandbox}");
    assert_eq!(attribute(&html, "iframe", "referrerpolicy"), "no-referrer");
    let frame = attribute(&html, "iframe", "src");
    frame_page(&site, &frame).await;

    // The session cookie can't follow the frame: it is scoped to /admin (the frame is not
    // under it) and SameSite=Strict (an opaque origin's requests to /admin/api are
    // cross-site), and the API answers a request without it 401.
    let (status, cookie, _) = do_login(&site.state, "jane", "hunter2hunter2").await;
    assert_eq!(status, StatusCode::OK);
    let cookie = cookie.unwrap();
    assert!(
        cookie.contains("SameSite=Strict") && cookie.contains("Path=/admin;"),
        "{cookie}"
    );
    assert!(!frame.starts_with("/admin"), "{frame}");
    let (status, _, _) = get(&site.state, "/admin/api/me", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The session cookie is no credential here: a forged or tampered token is refused even
    // alongside it, for pages and assets alike, and a session token is no preview token.
    let token = frame
        .trim_start_matches(&format!("{THEME_PREVIEW_MOUNT}/"))
        .trim_end_matches('/');
    let session_token = site.cookie.trim_start_matches("fp_session=");
    for bad in [
        format!("{token}x"),
        format!("x{token}"),
        session_token.to_owned(),
        "not-a-token".to_owned(),
    ] {
        for uri in [
            format!("{THEME_PREVIEW_MOUNT}/{bad}/"),
            format!("{THEME_PREVIEW_MOUNT}/{bad}/hello"),
            format!("{THEME_PREVIEW_MOUNT}/{bad}/_assets/0/css/site.css"),
        ] {
            let (status, headers, body) = get(&site.state, &uri, Some(&site.cookie)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
            assert_sandboxed(&headers);
        }
    }
    // A real token's asset that the tree does not ship is a 404 too.
    let (status, headers, _) =
        get(&site.state, &format!("{frame}_assets/0/css/nope.css"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
}

#[tokio::test]
async fn the_islands_load_from_an_opaque_origin() {
    let dir = tempfile::tempdir().unwrap();
    let islands = dir.path().join("islands");
    std::fs::create_dir_all(&islands).unwrap();
    std::fs::write(islands.join("islands.js"), "export {};").unwrap();
    let (_, state) = boot(dir.path());
    let state = state.with_islands_dir(islands);
    let (status, headers, body) = get(&state, "/_fp/islands/islands.js", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
}

#[tokio::test]
async fn the_preview_page_refuses_a_path_that_is_not_on_this_site() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    for path in [
        "https://evil.test/",
        "//evil.test/x",
        "/a?b=1",
        "/a%5Cb",
        "../../../admin/api/themes",
        "/a/./b",
        "/%252E%252e/admin/api/me",
    ] {
        let uri = format!(
            "/admin/theme-preview/{THEME}?path={}",
            path.replace('?', "%3F")
                .replace('=', "%3D")
                .replace(':', "%3A")
        );
        let (status, _, html) = get(&site.state, &uri, Some(&site.cookie)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {html}");
        assert!(!html.contains("<iframe"), "{html}");
    }
    // The site's own paths are framed as given, with one leading slash.
    let frame = open_preview(&site, "?rev=1&path=hello-world").await;
    assert!(frame.ends_with("/hello-world"), "{frame}");
}

#[tokio::test]
async fn a_draft_that_does_not_load_shows_its_problem_in_the_frame() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    site.write_base(0, "{% if %}").await;
    let frame = open_preview(&site, "").await;
    let (status, headers, html) = get(&site.state, &frame, None).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{html}");
    assert_sandboxed(&headers);
    assert!(
        html.contains("base.html"),
        "the problem names its file: {html}"
    );

    // So does preview_theme, as data.
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, site.cookie.parse().unwrap());
    let admin = session::authenticate(&headers, &site.state).await.unwrap();
    let preview = service::preview_theme(&site.state, &admin, THEME, "/", None)
        .await
        .unwrap();
    assert_eq!(preview.status, 500);
    assert!(preview.html.is_none());
    assert_eq!(preview.problems[0].path.as_deref(), Some("base.html"));
}
