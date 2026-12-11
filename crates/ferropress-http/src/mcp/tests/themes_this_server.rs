//! `list_themes` over MCP says what this instance serves for each theme, as the admin's list
//! does: the revision served, its fallback, and what it waits for.

use super::*;
use crate::admin::tests::themes_api::{Site, THEME};
use crate::admin::tests::themes_api_this_server::{publish_without_bytes, serve_live, serving};

/// `theme`'s entry in `list_themes`.
async fn listed(site: &Site, admin: &str, theme: &str) -> serde_json::Value {
    let themes = ok(&site.state, admin, "list_themes", json!({})).await;
    themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == theme)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn list_themes_says_what_this_server_serves_and_waits_for() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    serve_live(&site).await;
    assert_eq!(
        listed(&site, &admin, THEME).await["this_server"],
        serving(1, None)
    );

    let r2 = publish_without_bytes(&site).await;
    serve_live(&site).await;
    let theme = listed(&site, &admin, THEME).await;
    assert_eq!(theme["live_revision"], r2);
    assert_eq!(theme["this_server"]["served"], 1, "{theme}");
    assert_eq!(
        theme["this_server"]["waiting"],
        format!("r{r2}: its stored bytes are not here yet; trying again"),
        "{theme}"
    );
}
