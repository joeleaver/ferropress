//! `preview_theme` over MCP: the preview token each call mints for its asset URLs, the loaded
//! tree those calls share, and the credential the token lives no longer than.

use ferropress_auth::api_token;
use ferropress_core::api_tokens;

use super::*;
use crate::admin::tests::themes_api::{Site, THEME};
use crate::admin::tests::{login_cookie, send};

/// The first preview asset URL in a `preview_theme` answer's page.
fn asset_url(page: &Value) -> String {
    let html = page["html"].as_str().expect("the page rendered");
    let from = html
        .find("/_fp/theme-preview/")
        .expect("asset URLs under the preview");
    html[from..from + html[from..].find('"').unwrap()].to_owned()
}

/// Calls minting new tokens for one draft load its tree once: more calls than the cache
/// holds entries leave one entry, and each page's asset URLs carry that call's own token.
/// (When the token was part of the cache key, each call compiled the tree again, and eight
/// calls filled the cache.)
#[tokio::test]
async fn calls_with_new_tokens_share_one_loaded_tree_and_keep_their_own_asset_urls() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    site.write_base(0, &site.base_with_title("<title>Shared</title>").await)
        .await;

    let mut urls = Vec::new();
    for _ in 0..10 {
        // A new millisecond, so each call's token differs.
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        let page = ok(
            &site.state,
            &admin,
            "preview_theme",
            json!({"theme": THEME, "path": "/"}),
        )
        .await;
        assert_eq!(page["status"], 200, "{page}");
        assert!(
            !page["html"]
                .as_str()
                .unwrap()
                .contains("fp-preview-assets-"),
            "every asset URL got its prefix: {page}"
        );
        urls.push(asset_url(&page));
    }
    assert_eq!(site.state.theme_previews.len(), 1, "one tree, loaded once");
    let tokens: std::collections::HashSet<&str> = urls
        .iter()
        .map(|url| url.split('/').nth(3).expect("/_fp/theme-preview/{token}/…"))
        .collect();
    assert_eq!(tokens.len(), urls.len(), "each call minted its own token");
    for url in &urls {
        let (status, _) = public_get(&site.state, url).await;
        assert_eq!(status, StatusCode::OK, "{url}");
    }
}

/// A preview token minted over MCP lives as long as the API token that minted it: the
/// user's browser session logging out leaves it working, and revoking the API token ends it
/// at once. (When it was checked against the session, revoking the API token left the
/// preview readable for up to 15 minutes.)
#[tokio::test]
async fn an_mcp_preview_dies_with_its_api_token_not_with_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let page = ok(
        &site.state,
        &admin,
        "preview_theme",
        json!({"theme": THEME, "path": "/", "from": "live"}),
    )
    .await;
    let url = asset_url(&page);
    assert_eq!(public_get(&site.state, &url).await.0, StatusCode::OK);

    // The same user signs in to the admin and out again: their sessions end, the API
    // token (and so its preview) does not.
    let cookie = login_cookie(&site.state, "ada").await;
    let (status, _) = send(&site.state, "POST", "/admin/api/logout", &cookie, None).await;
    assert!(status.is_success(), "{status}");
    assert_eq!(
        public_get(&site.state, &url).await.0,
        StatusCode::OK,
        "{url}"
    );

    let (token, _) = api_tokens::find_by_digest(site.store.as_ref(), &api_token::digest(&admin))
        .await
        .unwrap()
        .expect("the API token exists");
    api_tokens::revoke(site.store.as_ref(), token.id)
        .await
        .unwrap();
    assert_eq!(
        public_get(&site.state, &url).await.0,
        StatusCode::NOT_FOUND,
        "{url}"
    );
}
