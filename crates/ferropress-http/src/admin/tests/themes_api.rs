//! The theme-editing admin routes (`docs/design/theme-editing-surface.md`, section 7.1),
//! driven through the real router against a file theme with a stored lineage (the bundled
//! example theme, copied into a themes dir and checked in as the server does at boot):
//! who may call them, and the edit → validate → publish → history → diff → revert path.
//! Conflicts and refusals are in `themes_api_conflicts`.

use std::path::{Path, PathBuf};

use serde_json::{Value as Json, json};

use super::*;
use crate::admin::api_tokens::service as tokens;
use crate::admin::themes::service;
use crate::admin::{AdminError, session};
use ferropress_serve::themes::stored::{LocalThemes, StoredThemes, scan_folders};

/// The bundled example theme's id.
pub(crate) const THEME: &str = "minimal";
/// The line of `base.html` the tests edit.
pub(crate) const TITLE_LINE: &str = "<title>{{ page_title }}</title>";

/// A site whose themes dir holds the example theme, checked in as the server's boot does
/// (its first revision and base recorded, `local_themes` set), and an Administrator's
/// session cookie.
pub(crate) struct Site {
    pub store: Arc<dyn RhypeStore>,
    pub state: AppState,
    pub cookie: String,
    pub themes_dir: PathBuf,
}

impl Site {
    pub(crate) async fn boot(dir: &Path) -> Self {
        let (store, state) = boot(dir);
        let themes_dir = dir.join("themes");
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal"),
            &themes_dir.join(THEME),
        );
        let site = Site {
            cookie: admin_cookie(&state, &store).await,
            store,
            state,
            themes_dir,
        };
        site.check_folders().await;
        site
    }

    /// Scan the themes dir and check each folder against the store, as the server does at
    /// boot and after a theme-development reload.
    pub(crate) async fn check_folders(&self) {
        let scan = scan_folders(&self.themes_dir);
        assert!(scan.failed.is_empty(), "the example theme loads");
        self.state
            .local_themes
            .replace(LocalThemes::from_scan(&scan));
        let gate = service::gate_site(&self.state).await.expect("gate site");
        let stored = StoredThemes::new(self.state.store.clone(), self.state.blobs.clone());
        for (theme, result) in stored.check_bases(&scan, None, &gate).await {
            result.unwrap_or_else(|e| panic!("checking {theme}'s folder: {e}"));
        }
    }

    /// Rewrite a file of the theme's folder (a deploy of new files).
    pub(crate) fn write_folder_file(&self, path: &str, content: &str) {
        std::fs::write(self.themes_dir.join(THEME).join(path), content).unwrap();
    }

    pub(crate) async fn call(
        &self,
        method: &str,
        uri: &str,
        body: Option<Json>,
    ) -> (StatusCode, Json) {
        send(&self.state, method, uri, &self.cookie, body).await
    }

    /// The live `base.html` with its title line replaced by `title`.
    pub(crate) async fn base_with_title(&self, title: &str) -> String {
        let (status, file) = self
            .call(
                "GET",
                &format!("/admin/api/themes/{THEME}/files/base.html"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{file}");
        let text = file["content"].as_str().unwrap();
        assert!(text.contains(TITLE_LINE));
        text.replace(TITLE_LINE, title)
    }

    /// Write `base.html` into the draft at `version`; answers the new version.
    pub(crate) async fn write_base(&self, version: u64, content: &str) -> u64 {
        let (status, body) = self
            .call(
                "PUT",
                &format!("/admin/api/themes/{THEME}/draft"),
                Some(json!({
                    "draft_version": version,
                    "files": [{"path": "base.html", "content": content}],
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["draft_version"].as_u64().unwrap()
    }

    /// Publish the draft at `version`.
    pub(crate) async fn publish(&self, version: u64, message: &str) -> (StatusCode, Json) {
        self.call(
            "POST",
            &format!("/admin/api/themes/{THEME}/publish"),
            Some(json!({"draft_version": version, "message": message})),
        )
        .await
    }
}

pub(crate) fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Every theme-editing route, with a body each would accept from an Administrator.
fn every_route() -> Vec<(&'static str, String, Option<Json>)> {
    let t = format!("/admin/api/themes/{THEME}");
    vec![
        ("GET", "/admin/api/themes".to_owned(), None),
        ("GET", format!("{t}/files"), None),
        ("GET", format!("{t}/files/base.html"), None),
        (
            "PUT",
            format!("{t}/draft"),
            Some(json!({"draft_version": 0, "files": [{"path": "a.html", "content": "x"}]})),
        ),
        ("DELETE", format!("{t}/draft?draft_version=1"), None),
        (
            "POST",
            format!("{t}/draft/reset"),
            Some(json!({"draft_version": 1})),
        ),
        (
            "POST",
            format!("{t}/draft/resolve"),
            Some(json!({"draft_version": 1, "resolutions": []})),
        ),
        ("POST", format!("{t}/validate?from=live"), None),
        (
            "POST",
            format!("{t}/publish"),
            Some(json!({"draft_version": 1})),
        ),
        ("GET", format!("{t}/revisions"), None),
        ("GET", format!("{t}/revisions/1"), None),
        ("GET", format!("{t}/diff?from=base&to=live"), None),
        ("POST", format!("{t}/revert"), Some(json!({"to": 1}))),
        ("POST", format!("{t}/rebase"), None),
        ("GET", format!("{t}/conflicts"), None),
        ("GET", format!("{t}/export?format=patch"), None),
        (
            "POST",
            format!("{t}/fork"),
            Some(json!({"new_id": "minimal-copy", "name": "Copy"})),
        ),
        ("GET", format!("{t}/lineage"), None),
        ("GET", format!("{t}/export?format=zip&scope=theme"), None),
        // The import's body is an archive, not JSON: refused before it is read, and
        // `themes_api_zip` sends an Editor a real one.
        ("POST", "/admin/api/themes/import".to_owned(), None),
    ]
}

#[tokio::test]
async fn an_editor_is_refused_every_route_and_an_editors_token_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    seed_user(&site.store, "eddie", "hunter2hunter2", "editor").await;
    let editor_cookie = login_cookie(&site.state, "eddie").await;

    for (method, uri, body) in every_route() {
        let (status, reply) = send(&site.state, method, &uri, &editor_cookie, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {reply}");
    }
    // Nothing reached the store: no draft was started.
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    let minimal = themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == THEME)
        .unwrap();
    assert!(minimal["draft"].is_null(), "{minimal}");

    // A token acts with its user's role: an Editor's token holds no `ManageThemes` either.
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::COOKIE, editor_cookie.parse().unwrap());
    let editor = session::authenticate(&headers, &site.state).await.unwrap();
    let minted = tokens::create(&site.state, &editor, "agent").await.unwrap();
    let token = tokens::authenticate(&site.state, &minted.secret)
        .await
        .unwrap();
    assert!(matches!(
        service::list_themes(&site.state, &token).await,
        Err(AdminError::Forbidden)
    ));
    assert!(matches!(
        service::validate(&site.state, &token, THEME, None).await,
        Err(AdminError::Forbidden)
    ));
    let copy = crate::admin::themes::wire::ForkTheme {
        revision: None,
        new_id: "minimal-copy".to_owned(),
        name: "Copy".to_owned(),
    };
    assert!(matches!(
        service::fork(&site.state, &token, THEME, &copy).await,
        Err(AdminError::Forbidden)
    ));
    assert!(matches!(
        service::lineage(&site.state, &token, THEME).await,
        Err(AdminError::Forbidden)
    ));
    // No fork was made by any of them.
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    assert!(stored.state("minimal-copy").await.unwrap().is_none());
}

#[tokio::test]
async fn edit_validate_publish_then_read_the_history_diff_and_revert() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");

    // The list: the built-in first, then the file theme with its lineage.
    let (status, themes) = site.call("GET", "/admin/api/themes", None).await;
    assert_eq!(status, StatusCode::OK, "{themes}");
    let ids: Vec<&str> = themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [ferropress_render_form::DEFAULT_THEME, THEME]);
    let minimal = &themes["themes"][1];
    assert_eq!(minimal["kind"], "files");
    assert_eq!(minimal["live_revision"], 1);
    assert_eq!(minimal["base"]["this_server"], "newest");
    assert_eq!(minimal["base"]["status"], "current");

    // Edit: the write answers its version and a clean quick check.
    let edited = site
        .base_with_title("<title>{{ page_title }} · edited</title>")
        .await;
    let (status, written) = site
        .call(
            "PUT",
            &format!("{t}/draft"),
            Some(json!({"draft_version": 0, "files": [
                {"path": "base.html", "content": edited},
                {"path": "assets/css/extra.css", "content_base64": "YXtjb2xvcjpyZWR9Cg=="},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(written["draft_version"], 1);
    assert_eq!(written["quick_check"]["errors"], json!([]), "{written}");

    // The draft's files, each marked against its base; the base64-written one reads back as
    // text (a stylesheet is text however it arrived).
    let (_, files) = site
        .call("GET", &format!("{t}/files?from=draft"), None)
        .await;
    let status_of = |path: &str| {
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == path)
            .map(|f| f["status"].as_str().unwrap().to_owned())
    };
    assert_eq!(status_of("base.html").as_deref(), Some("modified"));
    assert_eq!(status_of("assets/css/extra.css").as_deref(), Some("added"));
    assert_eq!(status_of("home.html").as_deref(), Some("unchanged"));
    let (_, extra) = site
        .call(
            "GET",
            &format!("{t}/files/assets/css/extra.css?from=draft"),
            None,
        )
        .await;
    assert_eq!(
        (extra["encoding"].as_str(), extra["content"].as_str()),
        (Some("utf8"), Some("a{color:red}\n"))
    );
    // Live is untouched until the publish.
    let (_, live) = site
        .call("GET", &format!("{t}/files/base.html"), None)
        .await;
    assert!(live["content"].as_str().unwrap().contains(TITLE_LINE));

    // Validate the draft: it passes, having rendered the site's pages.
    let (status, validation) = site.call("POST", &format!("{t}/validate"), None).await;
    assert_eq!(status, StatusCode::OK, "{validation}");
    assert_eq!(validation["ok"], true, "{validation}");
    assert!(!validation["pages_rendered"].as_array().unwrap().is_empty());

    // Publish: revision 2, by the Administrator, by session.
    let (status, published) = site.publish(1, "Mark edited pages").await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["number"], 2);
    assert_eq!(published["parent"], 1);
    assert_eq!(published["source"], "admin");
    assert_eq!(published["message"], "Mark edited pages");
    assert!(published["via_token"].is_null());
    assert_eq!(published["changes"]["modified"], json!(["base.html"]));
    assert_eq!(
        published["changes"]["added"],
        json!(["assets/css/extra.css"])
    );

    // The timeline, newest first, and one revision with its files and audit rows.
    let (_, page) = site.call("GET", &format!("{t}/revisions"), None).await;
    assert_eq!(
        (
            page["theme"]["live"].as_u64(),
            page["theme"]["head"].as_u64()
        ),
        (Some(2), Some(2))
    );
    let numbers: Vec<u64> = page["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [2, 1]);
    let (_, one) = site.call("GET", &format!("{t}/revisions/2"), None).await;
    assert!(
        one["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "assets/css/extra.css")
    );
    let actions: Vec<&str> = one["audit"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["action"].as_str())
        .collect();
    assert!(actions.contains(&"publish"), "{one}");

    // The diff from revision 1 to live: a patch per changed file.
    let (status, diff) = site
        .call("GET", &format!("{t}/diff?from=1&to=live"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{diff}");
    let base = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "base.html")
        .unwrap();
    assert_eq!(base["status"], "modified");
    assert!(
        base["patch"]
            .as_str()
            .unwrap()
            .contains("+<title>{{ page_title }} · edited</title>")
    );
    let extra = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "assets/css/extra.css")
        .unwrap();
    assert_eq!(extra["status"], "added");
    assert!(extra["patch"].as_str().unwrap().contains("+a{color:red}"));

    // Revert to revision 1: published as revision 3, the edit gone.
    let (status, reverted) = site
        .call(
            "POST",
            &format!("{t}/revert"),
            Some(json!({"to": 1, "message": "Undo"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reverted}");
    assert_eq!(reverted["number"], 3);
    assert_eq!(reverted["source"], "revert");
    assert_eq!(reverted["reverted_to"], 1);
    let (_, live) = site
        .call("GET", &format!("{t}/files/base.html"), None)
        .await;
    assert!(live["content"].as_str().unwrap().contains(TITLE_LINE));
    let (_, diff) = site
        .call("GET", &format!("{t}/diff?from=1&to=live"), None)
        .await;
    assert_eq!(diff["files"], json!([]), "{diff}");
}

#[tokio::test]
async fn a_draft_is_reset_and_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let edited = site.base_with_title("<title>x</title>").await;
    let v1 = site.write_base(0, &edited).await;

    // Reset base.html: the draft holds the base's version again.
    let (status, reset) = site
        .call(
            "POST",
            &format!("{t}/draft/reset"),
            Some(json!({"draft_version": v1, "paths": ["base.html"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reset}");
    let v2 = reset["draft_version"].as_u64().unwrap();
    assert!(v2 > v1);
    let (_, diff) = site
        .call("GET", &format!("{t}/diff?from=live&to=draft"), None)
        .await;
    assert_eq!(diff["files"], json!([]), "{diff}");

    // Discard needs the current version: a stale one is a conflict, the current one goes.
    let (status, _) = site
        .call("DELETE", &format!("{t}/draft?draft_version={v1}"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, body) = site
        .call("DELETE", &format!("{t}/draft?draft_version={v2}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = site
        .call("GET", &format!("{t}/files?from=draft"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
