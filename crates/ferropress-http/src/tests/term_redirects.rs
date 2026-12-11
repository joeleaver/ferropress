//! Issue #97: a category or tag whose slug or parent changes keeps its old URLs working.
//! Each old archive URL — the archive, its later pages, its two feeds, and every descendant's
//! — redirects to the new one, and a redirect that pointed at an old archive follows it.
//! End to end on a live site (the real regen loop reloads the redirect table and the
//! taxonomy set off the change feed), through the admin API and through MCP: both call the
//! one Terms service.

use serde_json::json;

use super::archives::seed_taxonomy;
use super::live_site::{LiveSite, boot_live};
use super::redirect_admin::until_answers;
use super::*;
use crate::mcp::tests::{ok, token_for};

const MOVED: StatusCode = StatusCode::MOVED_PERMANENTLY;

/// A live site with a hierarchical `category` and a flat `tag` taxonomy.
pub(super) async fn site_with_taxonomies(dir: &std::path::Path) -> LiveSite {
    let site = boot_live(dir).await;
    seed_taxonomy(&site.store, "category", true).await;
    seed_taxonomy(&site.store, "tag", false).await;
    site
}

/// Admin `POST /admin/api/terms`; the new term's id.
pub(super) async fn admin_term(site: &LiveSite, cookie: &str, body: serde_json::Value) -> u64 {
    let (code, json) = site.admin("POST", "/admin/api/terms", cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{json}");
    json["id"].as_u64().expect("term id")
}

/// Admin `PUT /admin/api/terms/{id}` → (status, body).
pub(super) async fn admin_update(
    site: &LiveSite,
    cookie: &str,
    id: u64,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    site.admin("PUT", &format!("/admin/api/terms/{id}"), cookie, body)
        .await
}

/// Every URL of the archive at `old` answers a 301 to the same URL of the archive at `new`.
async fn archive_redirects(site: &LiveSite, old: &str, new: &str) {
    for suffix in ["", "/feed", "/feed/atom", "/page/2", "/page/7"] {
        until_answers(
            site,
            &format!("{old}{suffix}"),
            (MOVED, Some(&format!("{new}{suffix}"))),
        )
        .await;
    }
}

#[tokio::test]
async fn an_admin_slug_change_redirects_the_archive_its_pages_feeds_and_children() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let fiction = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "Fiction" }),
    )
    .await;
    admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "Space Opera", "parent": fiction }),
    )
    .await;
    until_answers(
        &site,
        "/category/fiction/space-opera",
        (StatusCode::OK, None),
    )
    .await;

    let (code, json) = admin_update(
        &site,
        &cookie,
        fiction,
        json!({ "name": "Fiction", "slug": "sf" }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");

    archive_redirects(&site, "/category/fiction", "/category/sf").await;
    archive_redirects(
        &site,
        "/category/fiction/space-opera",
        "/category/sf/space-opera",
    )
    .await;
    until_answers(&site, "/category/sf/space-opera", (StatusCode::OK, None)).await;
    // A page of an archive that never existed is no one's: the carry needs a redirect.
    until_answers(
        &site,
        "/category/nothing/page/2",
        (StatusCode::NOT_FOUND, None),
    )
    .await;

    // A tag (flat) moves the same way.
    let tag = admin_term(&site, &cookie, json!({ "taxonomy": "tag", "name": "Rust" })).await;
    let (code, json) = admin_update(
        &site,
        &cookie,
        tag,
        json!({ "name": "Rust", "slug": "rust-lang" }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    archive_redirects(&site, "/tag/rust", "/tag/rust-lang").await;
}

#[tokio::test]
async fn a_parent_change_moves_the_childs_urls_and_redirects_pointing_at_them_follow() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let fiction = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "Fiction" }),
    )
    .await;
    let opera = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "Space Opera", "parent": fiction }),
    )
    .await;

    // An administrator's redirect to the child's archive, and one to its feed.
    for (from, to) in [
        ("/promo", "/category/fiction/space-opera?ref=promo"),
        ("/promo-feed", "/category/fiction/space-opera/feed"),
    ] {
        let (code, json) = site
            .admin(
                "POST",
                "/admin/api/redirects",
                &cookie,
                json!({ "from_path": from, "to_path": to }),
            )
            .await;
        assert_eq!(code, StatusCode::CREATED, "{json}");
    }

    // Re-parent the child to the top level: its URLs move, its parent's don't.
    let (code, json) = admin_update(
        &site,
        &cookie,
        opera,
        json!({ "name": "Space Opera", "parent": null }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    archive_redirects(
        &site,
        "/category/fiction/space-opera",
        "/category/space-opera",
    )
    .await;
    until_answers(&site, "/category/fiction", (StatusCode::OK, None)).await;

    // The administrator's redirects were repointed (not chained), keep their query, and stay
    // manual.
    until_answers(
        &site,
        "/promo",
        (MOVED, Some("/category/space-opera?ref=promo")),
    )
    .await;
    until_answers(
        &site,
        "/promo-feed",
        (MOVED, Some("/category/space-opera/feed")),
    )
    .await;
    let (_, list) = site
        .admin("GET", "/admin/api/redirects", &cookie, json!(null))
        .await;
    let rows = list["redirects"].as_array().expect("redirect rows");
    let promo = rows
        .iter()
        .find(|r| r["from_path"] == "/promo")
        .expect("the promo redirect");
    assert_eq!(promo["to_path"], "/category/space-opera?ref=promo");
    assert_eq!(promo["origin"], "manual");
    let auto = rows
        .iter()
        .find(|r| r["from_path"] == "/category/fiction/space-opera")
        .expect("the move's own redirect");
    assert_eq!(auto["to_path"], "/category/space-opera");
    assert_eq!(auto["origin"], "auto");

    // Moving it back retires the redirect from the path it takes again, and the earlier
    // automatic redirect is repointed rather than chained.
    let (code, json) = admin_update(
        &site,
        &cookie,
        opera,
        json!({ "name": "Space Opera", "parent": fiction }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    until_answers(
        &site,
        "/category/fiction/space-opera",
        (StatusCode::OK, None),
    )
    .await;
    archive_redirects(
        &site,
        "/category/space-opera",
        "/category/fiction/space-opera",
    )
    .await;
    until_answers(
        &site,
        "/promo",
        (MOVED, Some("/category/fiction/space-opera?ref=promo")),
    )
    .await;
    let (_, list) = site
        .admin("GET", "/admin/api/redirects", &cookie, json!(null))
        .await;
    let froms: Vec<&str> = list["redirects"]
        .as_array()
        .expect("redirect rows")
        .iter()
        .filter_map(|r| r["from_path"].as_str())
        .collect();
    assert!(
        !froms.contains(&"/category/fiction/space-opera"),
        "a live archive's path is no redirect source: {froms:?}"
    );
}

#[tokio::test]
async fn a_move_onto_an_administrators_redirect_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let cookie = site.admin_session("owner").await;
    let news = admin_term(
        &site,
        &cookie,
        json!({ "taxonomy": "category", "name": "News" }),
    )
    .await;
    let (code, json) = site
        .admin(
            "POST",
            "/admin/api/redirects",
            &cookie,
            json!({ "from_path": "/category/updates/feed", "to_path": "/feed.xml" }),
        )
        .await;
    assert_eq!(code, StatusCode::CREATED, "{json}");

    let (code, json) = admin_update(
        &site,
        &cookie,
        news,
        json!({ "name": "News", "slug": "updates" }),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    assert!(
        json.to_string().contains("an administrator must delete it"),
        "{json}"
    );
    // Nothing moved, and nothing was recorded.
    until_answers(&site, "/category/news", (StatusCode::OK, None)).await;
    let (_, list) = site
        .admin("GET", "/admin/api/redirects", &cookie, json!(null))
        .await;
    assert_eq!(
        list["redirects"].as_array().map(Vec::len),
        Some(1),
        "{list}"
    );
}

#[tokio::test]
async fn an_mcp_slug_change_redirects_the_old_urls_and_repoints_redirects() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site_with_taxonomies(tmp.path()).await;
    let token = token_for(&site.store, "eve", "editor").await;
    let admin = token_for(&site.store, "root", "administrator").await;
    let made = ok(
        &site.state,
        &token,
        "create_term",
        json!({ "taxonomy": "category", "name": "Fiction" }),
    )
    .await;
    let fiction = made["id"].as_u64().expect("term id");
    ok(
        &site.state,
        &token,
        "create_term",
        json!({ "taxonomy": "category", "name": "Space Opera", "parent": fiction }),
    )
    .await;
    ok(
        &site.state,
        &admin,
        "create_redirect",
        json!({ "from_path": "/books", "to_path": "/category/fiction" }),
    )
    .await;

    ok(
        &site.state,
        &token,
        "update_term",
        json!({ "id": fiction, "slug": "sf" }),
    )
    .await;
    archive_redirects(&site, "/category/fiction", "/category/sf").await;
    archive_redirects(
        &site,
        "/category/fiction/space-opera",
        "/category/sf/space-opera",
    )
    .await;
    until_answers(&site, "/books", (MOVED, Some("/category/sf"))).await;
    let listed = ok(&site.state, &admin, "list_redirects", json!({})).await;
    let books = listed["redirects"]
        .as_array()
        .expect("redirect rows")
        .iter()
        .find(|r| r["from_path"] == "/books")
        .cloned()
        .expect("the books redirect");
    assert_eq!(books["to_path"], "/category/sf", "repointed, not chained");
}
