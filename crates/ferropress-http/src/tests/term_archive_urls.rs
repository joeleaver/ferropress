//! Issue #182: a term archive and the redirects at its URLs, beyond a move's own (#97,
//! `term_redirects`). Creating a term retires the automatic redirects at its archive's URLs
//! and is refused at a manual one's source, as creating a post or page is; a manual
//! redirect from an archive's later page is checked too; and a move repoints redirects to
//! the old archive's later pages. End to end on a live site, through the admin API and
//! MCP.

use serde_json::json;

use super::live_site::LiveSite;
use super::redirect_admin::until_answers;
use super::redirects::seed_redirect;
use super::term_redirects::{admin_term, admin_update, site_with_taxonomies};
use super::*;
use crate::mcp::tests::{refused, token_for};

/// The Redirects list as `(from_path, to_path, origin)`.
async fn redirect_rows(site: &LiveSite, cookie: &str) -> Vec<(String, String, String)> {
    let (code, list) = site
        .admin("GET", "/admin/api/redirects", cookie, json!(null))
        .await;
    assert_eq!(code, StatusCode::OK, "{list}");
    list["redirects"]
        .as_array()
        .expect("redirect rows")
        .iter()
        .map(|r| {
            let field = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
            (field("from_path"), field("to_path"), field("origin"))
        })
        .collect()
}

/// An administrator's redirect `from → to`.
async fn manual_redirect(site: &LiveSite, cookie: &str, from: &str, to: &str) {
    let (code, json) = site
        .admin(
            "POST",
            "/admin/api/redirects",
            cookie,
            json!({ "from_path": from, "to_path": to }),
        )
        .await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
}

#[tokio::test]
async fn creating_a_term_retires_the_automatic_redirects_at_its_archive() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let first = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "A" }),
    )
    .await;
    let (code, json) =
        admin_update(&site, &cookie, first, json!({ "name": "B", "slug": "b" })).await;
    assert_eq!(code, StatusCode::OK, "{json}");
    until_answers(
        &site,
        "/category/a/page/9",
        (StatusCode::MOVED_PERMANENTLY, Some("/category/b/page/9")),
    )
    .await;

    // An automatic redirect from one of the old archive's later pages, as a moved post's
    // own would be.
    seed_redirect(&site.store, "/category/a/page/2", "/elsewhere").await;
    until_answers(
        &site,
        "/category/a/page/2",
        (StatusCode::MOVED_PERMANENTLY, Some("/elsewhere")),
    )
    .await;

    // A new term takes the old path: its archive, feeds and pages are its own now.
    admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "A" }),
    )
    .await;
    until_answers(&site, "/category/a", (StatusCode::OK, None)).await;
    // A page past the new archive's last is a 404, not a carry to the renamed one.
    until_answers(&site, "/category/a/page/9", (StatusCode::NOT_FOUND, None)).await;
    let froms: Vec<String> = redirect_rows(&site, &cookie)
        .await
        .into_iter()
        .map(|(from, _, _)| from)
        .collect();
    for url in [
        "/category/a",
        "/category/a/feed",
        "/category/a/feed/atom",
        "/category/a/page/2",
    ] {
        assert!(!froms.iter().any(|f| f == url), "{url} retired: {froms:?}");
    }
    // The renamed term's own redirects stay.
    until_answers(&site, "/category/b", (StatusCode::OK, None)).await;
}

#[tokio::test]
async fn creating_a_term_at_an_administrators_redirect_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    manual_redirect(&site, &cookie, "/category/news/page/2", "/archive").await;
    manual_redirect(&site, &cookie, "/tag/rust/feed", "/feed.xml").await;
    manual_redirect(&site, &cookie, "/tag/go", "/golang").await;

    // The admin's create: a manual redirect from one of the archive's later pages.
    let (code, json) = site
        .admin(
            "POST",
            "/admin/api/terms",
            &cookie,
            json!({ "taxonomy": "category", "name": "News" }),
        )
        .await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    assert!(json.to_string().contains("/category/news/page/2"), "{json}");

    // MCP's create_term: one from the archive's feed.
    let token = token_for(&site.store, "eve", "editor").await;
    assert_eq!(
        refused(
            &site.state,
            &token,
            "create_term",
            json!({ "taxonomy": "tag", "name": "Rust" }),
        )
        .await,
        "conflict"
    );

    // A new post's inline tag: refused, and the post not created.
    let (code, json) = site
        .admin(
            "POST",
            "/admin/api/posts",
            &cookie,
            json!({
                "title": "Gophers",
                "block_tree": paragraph_block_tree_json(),
                "new_terms": [{ "taxonomy": "tag", "name": "Go" }],
            }),
        )
        .await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    assert!(json.to_string().contains("/tag/go"), "{json}");
    let (_, posts) = site
        .admin("GET", "/admin/api/posts", &cookie, json!(null))
        .await;
    assert!(!posts.to_string().contains("Gophers"), "no post: {posts}");
    let (_, tags) = site
        .admin("GET", "/admin/api/terms?taxonomy=tag", &cookie, json!(null))
        .await;
    assert_eq!(tags["terms"], json!([]), "no tag: {tags}");

    // A save of an existing post: refused in the plan, before anything is written, so
    // the save is not torn (its title and status kept, no tag attached or created).
    let (code, made) = site
        .admin(
            "POST",
            "/admin/api/posts",
            &cookie,
            json!({
                "title": "Gophers",
                "slug": "gophers",
                "block_tree": paragraph_block_tree_json(),
            }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{made}");
    let post = made["id"].as_u64().expect("post id");
    let (code, json) = site
        .admin(
            "PUT",
            &format!("/admin/api/posts/{post}"),
            &cookie,
            json!({
                "title": "Renamed",
                "slug": "gophers",
                "status": "published",
                "block_tree": paragraph_block_tree_json(),
                "terms": [],
                "new_terms": [{ "taxonomy": "tag", "name": "Go" }],
            }),
        )
        .await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["field"], "new_terms", "{json}");
    assert!(json.to_string().contains("/tag/go"), "{json}");
    let (_, read) = site
        .admin(
            "GET",
            &format!("/admin/api/posts/{post}"),
            &cookie,
            json!(null),
        )
        .await;
    assert_eq!(read["title"], "Gophers", "{read}");
    assert_eq!(read["status"], "draft", "{read}");
    assert_eq!(read["terms"], json!([]), "{read}");
    let (_, tags) = site
        .admin("GET", "/admin/api/terms?taxonomy=tag", &cookie, json!(null))
        .await;
    assert_eq!(tags["terms"], json!([]), "no tag: {tags}");
    // No tag was created, and every redirect is still there.
    assert_eq!(redirect_rows(&site, &cookie).await.len(), 3);
}

#[tokio::test]
async fn a_move_onto_an_archive_whose_later_page_an_administrator_redirects_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let news = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "News" }),
    )
    .await;
    manual_redirect(&site, &cookie, "/category/updates/page/3", "/archive").await;

    let (code, json) = admin_update(
        &site,
        &cookie,
        news,
        json!({ "name": "News", "slug": "updates" }),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    assert!(
        json.to_string().contains("/category/updates/page/3"),
        "{json}"
    );
    until_answers(&site, "/category/news", (StatusCode::OK, None)).await;
}

#[tokio::test]
async fn a_move_repoints_redirects_to_the_old_archives_later_pages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let old = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "Old" }),
    )
    .await;
    manual_redirect(&site, &cookie, "/second", "/category/old/page/2?ref=x").await;
    // Not a later page of `old`: page 1, a non-canonical number, another archive's page.
    manual_redirect(&site, &cookie, "/first", "/category/old/page/1").await;
    manual_redirect(&site, &cookie, "/padded", "/category/old/page/02").await;
    manual_redirect(&site, &cookie, "/child", "/category/old/kid/page/2").await;

    let (code, json) =
        admin_update(&site, &cookie, old, json!({ "name": "Old", "slug": "new" })).await;
    assert_eq!(code, StatusCode::OK, "{json}");

    let rows = redirect_rows(&site, &cookie).await;
    let to = |from: &str| {
        rows.iter()
            .find(|(f, _, _)| f == from)
            .map(|(_, to, origin)| (to.clone(), origin.clone()))
            .unwrap_or_else(|| panic!("no redirect from {from}: {rows:?}"))
    };
    assert_eq!(
        to("/second"),
        ("/category/new/page/2?ref=x".to_owned(), "manual".to_owned())
    );
    assert_eq!(to("/first").0, "/category/old/page/1");
    assert_eq!(to("/padded").0, "/category/old/page/02");
    assert_eq!(to("/child").0, "/category/old/kid/page/2");
    // One hop, not two through the page carry.
    until_answers(
        &site,
        "/second",
        (
            StatusCode::MOVED_PERMANENTLY,
            Some("/category/new/page/2?ref=x"),
        ),
    )
    .await;
}
