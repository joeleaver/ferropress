//! Deleting and restoring a theme over the admin routes
//! (`docs/design/theme-editing-surface.md`, sections 6.1 and 7.1): a fork is deleted, stops
//! being served and listed, shows in the deleted themes with who deleted it, leaves its own
//! fork alone, and comes back whole; and every theme a delete must not hide is refused.

use serde_json::{Value as Json, json};

use super::themes_api::{Site, THEME};
use super::*;
use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;

/// Fork `source`'s live revision (or the built-in) as `new_id`.
async fn fork(site: &Site, source: &str, new_id: &str) {
    let (status, body) = site
        .call(
            "POST",
            &format!("/admin/api/themes/{source}/fork"),
            Some(json!({"new_id": new_id, "name": format!("{new_id} copy")})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Serve `theme`'s current state on this instance, as the regen loop does on the change
/// feed's `ThemeState` change.
async fn refresh(site: &Site, theme: &str) {
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh(theme)
        .await
        .expect("refresh the served theme");
}

/// The ids `GET /admin/api/themes` lists.
async fn listed(site: &Site) -> Vec<String> {
    let (status, body) = site.call("GET", "/admin/api/themes", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    ids(&body["themes"], "id")
}

/// The deleted themes, `GET /admin/api/themes/deleted`.
async fn deleted(site: &Site) -> Json {
    let (status, body) = site.call("GET", "/admin/api/themes/deleted", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["themes"].clone()
}

fn ids(list: &Json, key: &str) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|t| t[key].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_fork_is_deleted_and_restored_whole() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    fork(&site, DEFAULT_THEME, "press").await;
    fork(&site, "press", "press-2").await;
    refresh(&site, "press").await;
    assert!(site.state.theme.settings_of("press").is_some(), "served");
    assert!(deleted(&site).await.as_array().unwrap().is_empty());

    let (status, body) = site.call("DELETE", "/admin/api/themes/press", None).await;
    assert_eq!((status, &body), (StatusCode::OK, &json!({})));
    refresh(&site, "press").await;
    assert!(
        site.state.theme.settings_of("press").is_none(),
        "a deleted theme is no longer served"
    );
    assert!(!listed(&site).await.contains(&"press".to_owned()));
    let gone = deleted(&site).await;
    assert_eq!(ids(&gone, "id"), ["press"]);
    assert_eq!(gone[0]["name"], "press copy");
    assert_eq!(gone[0]["deleted_by"], "User jane");
    assert_eq!(gone[0]["via_token"], Json::Null);
    assert_eq!(gone[0]["forked_from"], DEFAULT_THEME);
    assert_eq!(
        (gone[0]["live_revision"].as_u64(), gone[0]["head"].as_u64()),
        (Some(1), Some(1))
    );
    assert!(gone[0]["deleted_at"].as_i64().unwrap() > 0);

    // Its history stays readable; its fork is untouched and still names it, marked.
    let (status, _) = site
        .call("GET", "/admin/api/themes/press/revisions/1", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, timeline) = site
        .call("GET", "/admin/api/themes/press/revisions", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{timeline}");
    assert_eq!(
        timeline["theme"]["deleted_at"], gone[0]["deleted_at"],
        "the timeline says when it was deleted: {timeline}"
    );
    assert_eq!(timeline["revisions"][0]["number"], 1, "{timeline}");
    assert!(listed(&site).await.contains(&"press-2".to_owned()));
    let (_, lineage) = site
        .call("GET", "/admin/api/themes/press-2/lineage", None)
        .await;
    assert_eq!(lineage["ancestors"][1]["theme"], "press", "{lineage}");
    assert_eq!(lineage["ancestors"][1]["deleted"], true, "{lineage}");
    let (_, down) = site
        .call("GET", "/admin/api/themes/press/lineage", None)
        .await;
    assert_eq!(down["descendants"][0]["theme"], "press-2", "{down}");
    assert_eq!(down["descendants"][0]["store_owned"], true, "{down}");

    let (status, body) = site
        .call("POST", "/admin/api/themes/press/restore", None)
        .await;
    assert_eq!((status, &body), (StatusCode::OK, &json!({})));
    refresh(&site, "press").await;
    assert!(
        site.state.theme.settings_of("press").is_some(),
        "served again"
    );
    assert!(listed(&site).await.contains(&"press".to_owned()));
    assert!(deleted(&site).await.as_array().unwrap().is_empty());
    let (_, timeline) = site
        .call("GET", "/admin/api/themes/press/revisions", None)
        .await;
    assert_eq!(timeline["theme"]["deleted_at"], Json::Null, "{timeline}");
}

#[tokio::test]
async fn delete_refuses_each_theme_it_must_not_hide_saying_why() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    fork(&site, DEFAULT_THEME, "press").await;
    refresh(&site, "press").await;

    let (status, body) = site
        .call("DELETE", "/admin/api/themes/letterpress", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"].as_str().unwrap().contains("built-in"),
        "{body}"
    );
    let (status, body) = site
        .call("DELETE", &format!("/admin/api/themes/{THEME}"), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("folder"), "{body}");
    let (status, _) = site.call("DELETE", "/admin/api/themes/nobody", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The active theme.
    let (status, saved) = site
        .call(
            "PUT",
            "/admin/api/settings",
            Some(json!({"values": {"appearance.theme": "press"}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, body) = site.call("DELETE", "/admin/api/themes/press", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"].as_str().unwrap().contains("the site uses"),
        "{body}"
    );
    assert!(listed(&site).await.contains(&"press".to_owned()));

    // Restore refuses a theme that is not deleted, and an unknown one.
    let (status, _) = site
        .call("POST", "/admin/api/themes/press/restore", None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = site
        .call("POST", "/admin/api/themes/nobody/restore", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Only an Administrator (`ManageThemes`) may delete, restore or list deleted themes.
    seed_user(&site.store, "eddie", "hunter2hunter2", "editor").await;
    let editor = login_cookie(&site.state, "eddie").await;
    for (method, uri) in [
        ("DELETE", "/admin/api/themes/press"),
        ("POST", "/admin/api/themes/press/restore"),
        ("GET", "/admin/api/themes/deleted"),
    ] {
        let (status, body) = do_json(&site.state, method, uri, &editor, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
    }
}

/// A theme may take the id of any fixed path beside `{id}` (`import`, `deleted`, and whatever
/// `api_routes` adds later, read from its source): its delete still reaches it, rather than
/// the fixed path answering 405, and its routes below the id still reach it too.
#[tokio::test]
async fn a_theme_named_like_a_fixed_path_is_deleted_too() {
    let names = crate::mcp::parity::tests::fixed_theme_siblings();
    assert!(names.len() >= 2, "{names:?}");
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    for id in &names {
        fork(&site, DEFAULT_THEME, id).await;
        let (status, body) = site
            .call("GET", &format!("/admin/api/themes/{id}/lineage"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
        let (status, body) = site
            .call("DELETE", &format!("/admin/api/themes/{id}"), None)
            .await;
        assert_eq!((status, &body), (StatusCode::OK, &json!({})), "{id}");
    }
    assert_eq!(ids(&deleted(&site).await, "id").len(), names.len());
    let listed = listed(&site).await;
    for id in &names {
        assert!(!listed.contains(id), "{id}");
    }
}

/// A settings save can't make a deleted theme the site's, even on an instance that still
/// serves it (the delete hasn't reached it yet, so it is still offered as a choice); a save
/// that keeps the current theme as it is still goes through.
#[tokio::test]
async fn a_settings_save_refuses_a_deleted_theme_this_instance_still_offers() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (_, settings) = site.call("GET", "/admin/api/settings", None).await;
    let current = settings["values"]["appearance.theme"].clone();
    fork(&site, DEFAULT_THEME, "press").await;
    refresh(&site, "press").await;
    let (status, body) = site.call("DELETE", "/admin/api/themes/press", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        site.state.theme.settings_of("press").is_some(),
        "this instance hasn't served the delete yet"
    );

    let (status, body) = site
        .call(
            "PUT",
            "/admin/api/settings",
            Some(json!({"values": {"appearance.theme": "press", "site.title": "Renamed"}})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "appearance.theme", "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("deleted"),
        "{body}"
    );
    let (_, settings) = site.call("GET", "/admin/api/settings", None).await;
    assert_eq!(
        settings["values"]["appearance.theme"], current,
        "the site keeps its theme"
    );
    assert_ne!(
        settings["values"]["site.title"], "Renamed",
        "nothing of the refused save is written"
    );

    let (status, body) = site
        .call(
            "PUT",
            "/admin/api/settings",
            Some(json!({"values": {"appearance.theme": current, "site.title": "Renamed"}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"]["site.title"], "Renamed");
}

/// `press`'s `base.html` as of `from` (`live`, `draft`, …).
async fn press_base(site: &Site, from: &str) -> String {
    let (status, base) = site
        .call(
            "GET",
            &format!("/admin/api/themes/press/files/base.html?from={from}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{base}");
    base["content"].as_str().unwrap().to_owned()
}

/// Write `press`'s `base.html` into its draft at `version`; answers the new version.
async fn write_press(site: &Site, version: u64, content: &str) -> u64 {
    let (status, body) = site
        .call(
            "PUT",
            "/admin/api/themes/press/draft",
            Some(json!({"draft_version": version,
                        "files": [{"path": "base.html", "content": content}]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["draft_version"].as_u64().unwrap()
}

/// A deleted theme takes no write until it is restored: a draft save, a publish, a revert
/// and a fork of it are each refused as not found, naming the delete, and none of them
/// changes its history, its draft or the theme list.
#[tokio::test]
async fn every_write_to_a_deleted_theme_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    fork(&site, DEFAULT_THEME, "press").await;
    // r2, so there is a revision to revert to; then an open draft to save and publish.
    let live = press_base(&site, "live").await;
    let version = write_press(&site, 0, &format!("{live}<!-- r2 -->\n")).await;
    let (status, body) = site
        .call(
            "POST",
            "/admin/api/themes/press/publish",
            Some(json!({"draft_version": version, "message": "r2"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let drafted = format!("{live}<!-- the draft -->\n");
    let version = write_press(&site, 0, &drafted).await;
    let (status, body) = site.call("DELETE", "/admin/api/themes/press", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let writes = [
        (
            "PUT",
            "/admin/api/themes/press/draft",
            json!({"draft_version": version,
                   "files": [{"path": "base.html", "content": "<!-- a save -->"}]}),
        ),
        (
            "POST",
            "/admin/api/themes/press/publish",
            json!({"draft_version": version, "message": "r3"}),
        ),
        (
            "POST",
            "/admin/api/themes/press/revert",
            json!({"to": 1, "message": "back"}),
        ),
        (
            "POST",
            "/admin/api/themes/press/fork",
            json!({"new_id": "press-2", "name": "press-2 copy"}),
        ),
    ];
    for (method, uri, body) in writes {
        let (status, answer) = site.call(method, uri, Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {answer}");
        assert!(
            answer["error"]
                .as_str()
                .is_some_and(|e| e.contains("press is deleted")),
            "{method} {uri} names the delete: {answer}"
        );
    }

    // Nothing changed: r2 is still live and the head, the draft is as it was, no fork.
    let (status, timeline) = site
        .call("GET", "/admin/api/themes/press/revisions", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{timeline}");
    assert_eq!(timeline["revisions"][0]["number"], 2, "{timeline}");
    let gone = deleted(&site).await;
    assert_eq!(
        (gone[0]["live_revision"].as_u64(), gone[0]["head"].as_u64()),
        (Some(2), Some(2)),
        "{gone}"
    );
    assert_eq!(
        press_base(&site, "draft").await,
        drafted,
        "the draft is kept"
    );
    assert!(!listed(&site).await.contains(&"press-2".to_owned()));
    let (status, body) = site
        .call("GET", "/admin/api/themes/press-2/revisions", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no fork was made: {body}");
}
