//! Redirects an agent manages over MCP, end to end on a live site: a redirect created with
//! `create_redirect` serves its status and `Location` on the public site, `update_redirect`
//! changes them, and `delete_redirect` stops it, through the real regen loop that reloads
//! the redirect table off the change feed, exactly as for the admin's own writes.

use serde_json::json;

use super::live_site::boot_live;
use super::redirect_admin::until_answers;
use super::*;
use crate::mcp::tests::{ok, token_for};

#[tokio::test]
async fn a_redirect_written_over_mcp_serves_changes_and_stops() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;

    let (status, _, _) = site.visit("/old-post").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let made = ok(
        &site.state,
        &token,
        "create_redirect",
        json!({ "from_path": "/old-post", "to_path": "/new-post" }),
    )
    .await;
    until_answers(
        &site,
        "/old-post/",
        (StatusCode::MOVED_PERMANENTLY, Some("/new-post")),
    )
    .await;

    ok(
        &site.state,
        &token,
        "update_redirect",
        json!({ "id": made["id"], "status_code": 307 }),
    )
    .await;
    until_answers(
        &site,
        "/old-post",
        (StatusCode::TEMPORARY_REDIRECT, Some("/new-post")),
    )
    .await;

    ok(
        &site.state,
        &token,
        "delete_redirect",
        json!({ "id": made["id"] }),
    )
    .await;
    until_answers(&site, "/old-post", (StatusCode::NOT_FOUND, None)).await;
}

/// Issue #82 over MCP, live: a source with spaces, written escaped, answers the request a
/// browser sends for it.
#[tokio::test]
async fn a_source_with_spaces_written_over_mcp_is_served() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    let made = ok(
        &site.state,
        &token,
        "create_redirect",
        json!({ "from_path": "/my%20old%20page", "to_path": "/new" }),
    )
    .await;
    assert_eq!(made["from_path"], "/my%20old%20page");
    until_answers(
        &site,
        "/my%20old%20page",
        (StatusCode::MOVED_PERMANENTLY, Some("/new")),
    )
    .await;
}
