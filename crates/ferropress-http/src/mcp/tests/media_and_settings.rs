//! Media, page and settings tools end to end.

use super::*;

/// A valid 1×1 PNG, base64.
const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";

#[tokio::test]
async fn media_uploads_lists_takes_alt_text_and_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;

    let up = ok(
        &state,
        &token,
        "upload_media",
        json!({ "filename": "Dot.png", "data_base64": TINY_PNG, "alt": "a dot" }),
    )
    .await;
    assert_eq!(up["mime_type"], "image/png");
    assert_eq!(
        (up["width"].as_u64(), up["height"].as_u64()),
        (Some(1), Some(1))
    );
    let id = up["id"].as_u64().unwrap();
    let url = up["url"].as_str().unwrap().to_owned();
    let (status, _) = public_get(&state, &url).await;
    assert_eq!(status, StatusCode::OK, "the original is served at {url}");

    let page = ok(&state, &token, "list_media", json!({})).await;
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["id"], id);

    let after = ok(
        &state,
        &token,
        "set_media_alt",
        json!({ "id": id, "alt": "a single pixel" }),
    )
    .await;
    assert_eq!(after["alt"], "a single pixel");

    let deleted = ok(&state, &token, "delete_media", json!({ "id": id })).await;
    assert_eq!(deleted["deleted"], id);
    assert_eq!(
        refused(&state, &token, "get_media", json!({ "id": id })).await,
        "not_found"
    );
}

#[tokio::test]
async fn media_refuses_bad_data_and_low_roles() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let author = token_for(&store, "ann", "author").await;
    let (is_error, answer) = call(
        &state,
        &author,
        "upload_media",
        json!({ "filename": "x.png", "data_base64": "not base64!" }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["field"], "data_base64");
    assert_eq!(
        refused(
            &state,
            &author,
            "upload_media",
            json!({ "filename": "x.txt", "data_base64": "aGVsbG8=" })
        )
        .await,
        "invalid_input",
        "not an image"
    );

    let contributor = token_for(&store, "cal", "contributor").await;
    assert_eq!(
        refused(
            &state,
            &contributor,
            "upload_media",
            json!({ "filename": "x.png", "data_base64": TINY_PNG })
        )
        .await,
        "forbidden"
    );
}

#[tokio::test]
async fn pages_nest_publish_and_serve_at_their_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;

    let parent = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "About", "status": "published", "markdown": "About us." }),
    )
    .await;
    assert_eq!(parent["path"], "about");
    let child = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Team", "parent": parent["id"], "markdown": "The *team*." }),
    )
    .await;
    assert_eq!(child["path"], "about/team");
    let child_id = child["id"].as_u64().unwrap();

    let published = ok(&state, &token, "publish_page", json!({ "id": child_id })).await;
    assert_eq!(published["status"], "published");
    let (status, html) = public_get(&state, "/about/team").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<em>team</em>"), "{html}");

    let page = ok(&state, &token, "get_page", json!({ "id": child_id })).await;
    assert_eq!(page["parent"], parent["id"]);
    assert_eq!(page["content"]["markdown"], "The *team*.");

    let moved = ok(
        &state,
        &token,
        "update_page",
        json!({ "id": child_id, "top_level": true }),
    )
    .await;
    assert_eq!(moved["path"], "team");

    let listed = ok(&state, &token, "list_pages", json!({})).await;
    assert_eq!(listed["pages"].as_array().unwrap().len(), 2);
    let templates = ok(&state, &token, "list_page_templates", json!({})).await;
    assert!(templates["templates"].is_array());

    // `mcp` is reserved: a page there would be shadowed by the endpoint.
    assert_eq!(
        refused(
            &state,
            &token,
            "create_page",
            json!({ "title": "MCP", "slug": "mcp" })
        )
        .await,
        "invalid_input"
    );
}

#[tokio::test]
async fn settings_are_an_administrators() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let editor = token_for(&store, "eve", "editor").await;

    let settings = ok(&state, &admin, "get_settings", json!({})).await;
    assert!(settings["values"].is_object());
    assert!(settings["schema"].is_object() || settings["schema"].is_array());

    let saved = ok(
        &state,
        &admin,
        "update_settings",
        json!({ "values": { "site.title": "Agent Weekly" } }),
    )
    .await;
    assert_eq!(saved["values"]["site.title"], "Agent Weekly");
    let reread = ok(&state, &admin, "get_settings", json!({})).await;
    assert_eq!(reread["values"]["site.title"], "Agent Weekly");

    assert_eq!(
        refused(&state, &editor, "get_settings", json!({})).await,
        "forbidden"
    );
    assert_eq!(
        refused(
            &state,
            &editor,
            "update_settings",
            json!({ "values": { "site.title": "Hijacked" } })
        )
        .await,
        "forbidden"
    );
}

/// MCP parity for the posts page: `update_settings` takes `reading.page_for_posts` and refuses
/// it as the settings screen does (not a published page, or the homepage), naming the field.
#[tokio::test]
async fn the_posts_page_is_set_and_refused_over_mcp_as_in_the_admin() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let page = |title: &str, status: &str| json!({ "title": title, "status": status, "markdown": "Body." });
    let home = ok(&state, &admin, "create_page", page("Home", "published")).await["id"]
        .as_u64()
        .unwrap();
    let blog = ok(&state, &admin, "create_page", page("Blog", "published")).await["id"]
        .as_u64()
        .unwrap();
    let draft = ok(&state, &admin, "create_page", page("Draft", "draft")).await["id"]
        .as_u64()
        .unwrap();

    let saved = ok(
        &state,
        &admin,
        "update_settings",
        json!({ "values": {
            "reading.show_on_front": "page",
            "reading.page_on_front": home,
            "reading.page_for_posts": blog,
        }}),
    )
    .await;
    assert_eq!(saved["values"]["reading.page_for_posts"], blog);
    let trash_view = ok(&state, &admin, "get_page", json!({ "id": blog })).await;
    assert_eq!(trash_view["is_posts_page"], true, "{trash_view}");

    for (posts_page, says) in [(draft, "must be published"), (home, "different pages")] {
        let (is_error, answer) = call(
            &state,
            &admin,
            "update_settings",
            json!({ "values": { "reading.page_for_posts": posts_page } }),
        )
        .await;
        assert!(is_error, "{answer}");
        assert_eq!(answer["field"], "reading.page_for_posts", "{answer}");
        assert!(answer.to_string().contains(says), "{answer}");
    }
}

/// MCP parity for analytics: `update_settings` sets the provider and id as the settings
/// screen does, saves the id canonical, and refuses one in the wrong format on its field.
#[tokio::test]
async fn analytics_is_set_and_refused_over_mcp_as_in_the_admin() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;

    let saved = ok(
        &state,
        &admin,
        "update_settings",
        json!({ "values": { "analytics.provider": "ga4", "analytics.id": "g-abc123" } }),
    )
    .await;
    assert_eq!(saved["values"]["analytics.provider"], "ga4");
    assert_eq!(saved["values"]["analytics.id"], "G-ABC123");

    let (is_error, answer) = call(
        &state,
        &admin,
        "update_settings",
        json!({ "values": { "analytics.id": "UA-1234-5" } }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert_eq!(answer["error"], "invalid_input", "{answer}");
    assert_eq!(answer["field"], "analytics.id", "{answer}");
    assert!(answer.to_string().contains("G-ABC123XYZ9"), "{answer}");

    let off = ok(
        &state,
        &admin,
        "update_settings",
        json!({ "values": { "analytics.provider": "none" } }),
    )
    .await;
    assert_eq!(off["values"]["analytics.provider"], "none");
}

/// MCP parity for author archives: `update_settings` turns them off as the settings screen
/// does, and `get_settings` reads the toggle back.
#[tokio::test]
async fn author_archives_are_switched_over_mcp_as_in_the_admin() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let settings = ok(&state, &admin, "get_settings", json!({})).await;
    assert_eq!(settings["values"]["reading.author_archives"], true);
    let saved = ok(
        &state,
        &admin,
        "update_settings",
        json!({ "values": { "reading.author_archives": false } }),
    )
    .await;
    assert_eq!(saved["values"]["reading.author_archives"], false);
    let reread = ok(&state, &admin, "get_settings", json!({})).await;
    assert_eq!(reread["values"]["reading.author_archives"], false);
}
