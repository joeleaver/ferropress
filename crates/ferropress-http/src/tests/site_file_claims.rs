//! A site file's path is claimed like a permalink, in both directions: a file can't take a
//! path the site itself routes, or one a post, page, archive, manual redirect or media alias
//! holds; and while a file holds a path, no post, page, term, redirect or media alias can
//! take it. An automatic redirect (a moved post's old address) gives way to a file, as it
//! gives way to a post.

use serde_json::json;

use super::live_site::boot_live;
use super::redirect_admin::until_answers;
use super::site_files::until_served;
use super::*;
use crate::mcp::tests::{call, ok, token_for};

const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";

/// The error kind and field of a refused tool call.
async fn refusal(state: &AppState, token: &str, tool: &str, args: serde_json::Value) -> String {
    let (is_error, answer) = call(state, token, tool, args).await;
    assert!(is_error, "{tool} should be refused: {answer}");
    answer["error"].as_str().unwrap_or_default().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_cant_take_a_path_something_else_holds() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;

    // The site's own routes and reserved prefixes: an invalid path, whatever is there.
    for path in [
        "/robots.txt",
        "/sitemap.xml",
        "/feed.xml",
        "/media/x.png",
        "/_fp/a.js",
        "/admin/x.html",
        "/api/x.json",
        "/mcp/x.json",
    ] {
        let kind = refusal(
            &site.state,
            &token,
            "upload_site_file",
            json!({ "path": path, "text": "x" }),
        )
        .await;
        assert_eq!(kind, "invalid_input", "{path}");
    }

    // Content (a draft included), a manual redirect and a media alias: a conflict.
    ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Draft", "slug": "draft.html", "status": "draft", "markdown": "Hi." }),
    )
    .await;
    ok(
        &site.state,
        &token,
        "create_redirect",
        json!({ "from_path": "/moved.html", "to_path": "/elsewhere" }),
    )
    .await;
    let media = ok(
        &site.state,
        &token,
        "upload_media",
        json!({ "filename": "a.png", "data_base64": TINY_PNG, "aliases": ["/old/a.png"] }),
    )
    .await;
    assert!(media["id"].is_u64(), "{media}");
    for path in ["/draft.html", "/moved.html", "/old/a.png"] {
        let kind = refusal(
            &site.state,
            &token,
            "upload_site_file",
            json!({ "path": path, "text": "x" }),
        )
        .await;
        assert_eq!(kind, "conflict", "{path}");
    }
    let listed = ok(&site.state, &token, "list_site_files", json!({})).await;
    assert_eq!(listed["files"], json!([]), "nothing refused was stored");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_else_can_take_a_files_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    ok(
        &site.state,
        &token,
        "upload_site_file",
        json!({ "path": "/tool.html", "text": "<p>tool</p>" }),
    )
    .await;

    // A new post at the path, and an existing one moved onto it.
    let kind = refusal(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Tool", "slug": "tool.html", "status": "draft", "markdown": "Hi." }),
    )
    .await;
    assert_eq!(kind, "conflict");
    let post = ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Other", "slug": "other", "status": "published", "markdown": "Hi." }),
    )
    .await;
    let kind = refusal(
        &site.state,
        &token,
        "update_post",
        json!({ "id": post["id"], "slug": "tool.html" }),
    )
    .await;
    assert_eq!(kind, "conflict");
    // A page, a redirect from the path, and a media alias at it.
    let kind = refusal(
        &site.state,
        &token,
        "create_page",
        json!({ "title": "Tool", "slug": "tool.html", "status": "draft", "markdown": "Hi." }),
    )
    .await;
    assert_eq!(kind, "conflict");
    let kind = refusal(
        &site.state,
        &token,
        "create_redirect",
        json!({ "from_path": "/tool.html", "to_path": "/elsewhere" }),
    )
    .await;
    assert_eq!(kind, "conflict");
    let kind = refusal(
        &site.state,
        &token,
        "upload_media",
        json!({ "filename": "b.png", "data_base64": TINY_PNG, "aliases": ["/tool.html"] }),
    )
    .await;
    assert_eq!(kind, "conflict");

    // The file still serves (waited for: the follower applies the upload a moment later).
    until_served(&site, "/tool.html", b"<p>tool</p>").await;
}

#[tokio::test]
async fn a_term_archive_and_a_file_never_share_a_path() {
    // No feed follower runs here, so the live taxonomy table never learns of a new term:
    // the state a busy feed leaves for a moment. The file's claim must not rely on it.
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = crate::mcp::tests::boot(tmp.path());
    crate::mcp::tests::seed_taxonomy(&store, "category", true, true).await;
    let token = token_for(&store, "root", "administrator").await;

    // A term first: its archive path is taken, though the live table doesn't know it yet.
    let made = ok(
        &state,
        &token,
        "create_term",
        json!({ "taxonomy": "category", "name": "Tool", "slug": "tool.html" }),
    )
    .await;
    assert_eq!(made["slug"], "tool.html", "the slug is kept as given");
    assert!(!state.taxonomies.term_path_owns("category/tool.html"));
    let kind = refusal(
        &state,
        &token,
        "upload_site_file",
        json!({ "path": "/category/tool.html", "text": "<p>tool</p>" }),
    )
    .await;
    assert_eq!(kind, "conflict", "the path is the term's archive");

    // A file first: no term can take its path.
    ok(
        &state,
        &token,
        "upload_site_file",
        json!({ "path": "/category/other.html", "text": "<p>tool</p>" }),
    )
    .await;
    let kind = refusal(
        &state,
        &token,
        "create_term",
        json!({ "taxonomy": "category", "name": "Other", "slug": "other.html" }),
    )
    .await;
    assert_eq!(kind, "conflict");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_move_cant_put_a_descendant_on_a_files_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    ok(
        &site.state,
        &token,
        "upload_site_file",
        json!({ "path": "/docs/tool.html", "text": "<p>tool</p>" }),
    )
    .await;
    let page = |slug: &str, parent: Option<u64>| json!({ "title": slug, "slug": slug, "status": "published", "markdown": "Hi.", "parent": parent });
    let guides = ok(&site.state, &token, "create_page", page("guides", None)).await;
    let guides_id = guides["id"].as_u64().expect("an id");
    ok(
        &site.state,
        &token,
        "create_page",
        page("tool.html", Some(guides_id)),
    )
    .await;

    // Renaming `guides` to `docs` moves its child to /docs/tool.html, the file's path.
    let kind = refusal(
        &site.state,
        &token,
        "update_page",
        json!({ "id": guides_id, "slug": "docs" }),
    )
    .await;
    assert_eq!(kind, "conflict", "the child would land on the file");
    until_served(&site, "/docs/tool.html", b"<p>tool</p>").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_automatic_redirect_gives_way_to_a_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;

    // A published post at /tool.html moves away: its old address redirects, automatically.
    let post = ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Tool", "slug": "tool.html", "status": "published", "markdown": "Hi." }),
    )
    .await;
    ok(
        &site.state,
        &token,
        "update_post",
        json!({ "id": post["id"], "slug": "tool-post" }),
    )
    .await;
    until_answers(
        &site,
        "/tool.html",
        (StatusCode::MOVED_PERMANENTLY, Some("/tool-post")),
    )
    .await;

    // A file takes the path: the redirect is retired and the file serves.
    ok(
        &site.state,
        &token,
        "upload_site_file",
        json!({ "path": "/tool.html", "text": "<p>tool</p>" }),
    )
    .await;
    until_answers(&site, "/tool.html", (StatusCode::OK, None)).await;
    let redirects = ok(&site.state, &token, "list_redirects", json!({})).await;
    assert!(
        !redirects.to_string().contains("/tool.html"),
        "the automatic redirect was retired: {redirects}"
    );
}

#[tokio::test]
async fn deleting_a_term_cant_move_a_child_archive_onto_a_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = crate::mcp::tests::boot(tmp.path());
    crate::mcp::tests::seed_taxonomy(&store, "category", true, true).await;
    let token = token_for(&store, "root", "administrator").await;
    let term = |args: serde_json::Value| {
        let (state, token) = (state.clone(), token.clone());
        async move { ok(&state, &token, "create_term", args).await["id"].clone() }
    };
    let parent = term(json!({ "taxonomy": "category", "name": "A", "slug": "a" })).await;
    term(json!({ "taxonomy": "category", "name": "Tool", "slug": "tool.html", "parent": parent }))
        .await;
    // Free now: the child's archive is at /category/a/tool.html.
    ok(
        &state,
        &token,
        "upload_site_file",
        json!({ "path": "/category/tool.html", "text": "<p>tool</p>" }),
    )
    .await;

    // Deleting `a` would move the child up, onto the file's path.
    let kind = refusal(&state, &token, "delete_term", json!({ "id": parent })).await;
    assert_eq!(kind, "conflict");
}
