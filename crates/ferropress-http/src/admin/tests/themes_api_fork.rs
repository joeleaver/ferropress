//! Forks, lineage and cross-theme diffs over the admin routes
//! (`docs/design/theme-editing-surface.md`, sections 6.2 and 7.1): fork the built-in and a
//! file theme at an old revision, edit, publish, export and activate the fork, follow its
//! lineage both ways, compare it with its source, and refuse an id that is taken.

use serde_json::{Value as Json, json};

use super::themes_api::{Site, THEME, TITLE_LINE};
use super::*;
use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;

/// Fork `source` (at `revision`, if given) as `new_id`.
async fn fork(
    site: &Site,
    source: &str,
    revision: Option<u64>,
    new_id: &str,
) -> (StatusCode, Json) {
    let mut body = json!({"new_id": new_id, "name": format!("{new_id} copy")});
    if let Some(n) = revision {
        body["revision"] = json!(n);
    }
    site.call(
        "POST",
        &format!("/admin/api/themes/{source}/fork"),
        Some(body),
    )
    .await
}

/// Serve `theme`'s live revision on this instance, as the regen loop does on the change
/// feed's `ThemeState` change.
async fn serve_live(site: &Site, theme: &str) {
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh(theme)
        .await
        .expect("serve the live revision");
}

/// The public page at `uri`, as a visitor gets it.
async fn visit(site: &Site, uri: &str) -> (StatusCode, String) {
    let resp = router(site.state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// Publish a draft of `theme` that sets `path` to `content`.
async fn publish_file(site: &Site, theme: &str, path: &str, content: &str) -> Json {
    let (status, written) = site
        .call(
            "PUT",
            &format!("/admin/api/themes/{theme}/draft"),
            Some(json!({"draft_version": 0, "files": [{"path": path, "content": content}]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    let (status, published) = site
        .call(
            "POST",
            &format!("/admin/api/themes/{theme}/publish"),
            Some(json!({"draft_version": written["draft_version"], "message": "edit"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    published
}

#[tokio::test]
async fn the_built_in_forks_then_edits_publishes_and_goes_live() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;

    let (status, forked) = fork(&site, DEFAULT_THEME, None, "press").await;
    assert_eq!(status, StatusCode::OK, "{forked}");
    assert_eq!(forked["id"], "press");
    assert_eq!(forked["revision"]["number"], 1);
    assert_eq!(forked["revision"]["source"], "fork");
    assert_eq!(forked["revision"]["base_hash"], "");
    assert_eq!(forked["revision"]["forked_from"]["theme_id"], DEFAULT_THEME);
    assert_eq!(forked["revision"]["forked_from"]["number"], 0);
    // The built-in takes no revision.
    let (status, refused) = fork(&site, DEFAULT_THEME, Some(1), "press-2").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["field"], "revision");

    // Listed as store-owned, forked from the built-in, with no base.
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    let press = themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "press")
        .unwrap()
        .clone();
    assert_eq!(press["kind"], "store");
    assert_eq!(press["name"], "press copy");
    assert_eq!(press["forked_from"], DEFAULT_THEME);
    assert!(press["base"].is_null(), "{press}");

    // Edit and publish it like any theme.
    let (_, base) = site
        .call("GET", "/admin/api/themes/press/files/base.html", None)
        .await;
    let marked = format!(
        "{}<!-- the press fork -->\n",
        base["content"].as_str().unwrap()
    );
    let published = publish_file(&site, "press", "base.html", &marked).await;
    assert_eq!(published["number"], 2);
    assert_eq!(published["base_hash"], "");
    let (_, history) = site
        .call("GET", "/admin/api/themes/press/revisions", None)
        .await;
    let sources: Vec<_> = history["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["source"].as_str().unwrap())
        .collect();
    assert_eq!(sources, ["admin", "fork"]);

    // Its export is the whole theme, against an empty folder.
    let (status, _) = site
        .call("GET", "/admin/api/themes/press/export", None)
        .await;
    assert_eq!(status, StatusCode::OK);

    // Activate it: the site renders the fork's live revision.
    serve_live(&site, "press").await;
    let (status, saved) = site
        .call(
            "PUT",
            "/admin/api/settings",
            Some(json!({"values": {"appearance.theme": "press"}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    site.state.theme.apply("press", serde_json::Map::new());
    assert_eq!(site.state.theme.rendered_id(), "press");
    let (status, page) = visit(&site, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<!-- the press fork -->"), "{page}");
}

#[tokio::test]
async fn a_file_theme_forks_at_an_old_revision_and_its_lineage_and_diff_follow() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    // r2 of the file theme changes the title; the fork copies r1.
    let titled = site
        .base_with_title("<title>{{ page_title }} · r2</title>")
        .await;
    let version = site.write_base(0, &titled).await;
    let (status, r2) = site.publish(version, "r2").await;
    assert_eq!(status, StatusCode::OK, "{r2}");

    let (status, forked) = fork(&site, THEME, Some(1), "minimal-old").await;
    assert_eq!(status, StatusCode::OK, "{forked}");
    assert_eq!(forked["revision"]["forked_from"]["number"], 1);
    let (_, base) = site
        .call("GET", "/admin/api/themes/minimal-old/files/base.html", None)
        .await;
    assert!(
        base["content"].as_str().unwrap().contains(TITLE_LINE),
        "r1's title"
    );
    let (_, manifest) = site
        .call(
            "GET",
            "/admin/api/themes/minimal-old/files/theme.toml",
            None,
        )
        .await;
    let manifest = manifest["content"].as_str().unwrap();
    assert!(manifest.contains("id = \"minimal-old\""), "{manifest}");
    assert!(
        manifest.contains("[settings.home_full_posts]"),
        "options kept"
    );

    // A fork of the fork, for lineage two deep.
    let (status, _) = fork(&site, "minimal-old", None, "minimal-older").await;
    assert_eq!(status, StatusCode::OK);

    let (status, up) = site
        .call("GET", "/admin/api/themes/minimal-older/lineage", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{up}");
    assert_eq!(
        up["ancestors"],
        json!([
            {"theme": THEME, "name": "Minimal (example theme)", "revision": 1, "deleted": false,
             "built_in": false, "ferropress_version": null},
            {"theme": "minimal-old", "name": "minimal-old copy", "revision": 1, "deleted": false,
             "built_in": false, "ferropress_version": null},
        ])
    );
    assert_eq!(up["descendants"], json!([]));
    let (_, down) = site
        .call("GET", &format!("/admin/api/themes/{THEME}/lineage"), None)
        .await;
    assert_eq!(down["ancestors"], json!([]));
    let forks: Vec<_> = down["descendants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["theme"].as_str().unwrap(),
                d["forked_from_theme"].as_str().unwrap(),
                d["forked_from_revision"].as_u64().unwrap(),
                d["depth"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        forks,
        [
            ("minimal-old", THEME, 1, 1),
            ("minimal-older", "minimal-old", 1, 2)
        ]
    );
    let (status, _) = site
        .call("GET", "/admin/api/themes/nope/lineage", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, builtin) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{DEFAULT_THEME}/lineage"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{builtin}");

    // Across themes: the fork against the source's r2 differs in the title and the manifest.
    let (status, diff) = site
        .call(
            "GET",
            &format!("/admin/api/themes/minimal-old/diff?from={THEME}@2&to=live"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{diff}");
    let paths: Vec<_> = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["base.html", "theme.toml"]);
    assert!(
        diff["files"][0]["patch"]
            .as_str()
            .unwrap()
            .contains("-<title>{{ page_title }} · r2</title>")
    );
    // Against the source's r1, only the manifest; `@live` names the source today (r2).
    let (_, at_fork) = site
        .call(
            "GET",
            &format!("/admin/api/themes/minimal-old/diff?from={THEME}@r1&to=1"),
            None,
        )
        .await;
    assert_eq!(at_fork["files"].as_array().unwrap().len(), 1, "{at_fork}");
    let (_, today) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{THEME}/diff?from=minimal-old@live&to={THEME}@live"),
            None,
        )
        .await;
    assert_eq!(today["files"].as_array().unwrap().len(), 2, "{today}");
    // Another theme's state is only for a diff, and only a revision or live.
    let (status, refused) = site
        .call(
            "GET",
            &format!("/admin/api/themes/minimal-old/files?from={THEME}@1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, refused) = site
        .call(
            "GET",
            &format!("/admin/api/themes/minimal-old/diff?from={THEME}@draft&to=live"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["field"], "from");
    let (status, _) = site
        .call(
            "GET",
            "/admin/api/themes/minimal-old/diff?from=nope@1&to=live",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Both sides in other themes: the path still has to name a theme.
    let (status, _) = site
        .call(
            "GET",
            &format!("/admin/api/themes/nope/diff?from={THEME}@1&to=minimal-old@live"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_taken_or_malformed_id_and_a_bad_source_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (status, _) = fork(&site, THEME, None, "mine").await;
    assert_eq!(status, StatusCode::OK);

    for taken in [THEME, "mine", DEFAULT_THEME, "a.b", ""] {
        let (status, refused) = fork(&site, THEME, None, taken).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{taken}: {refused}");
        assert_eq!(refused["field"], "new_id", "{taken}");
    }
    let (status, refused) = site
        .call(
            "POST",
            &format!("/admin/api/themes/{THEME}/fork"),
            Some(json!({"new_id": "fresh", "name": "  "})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["field"], "name");
    let (status, _) = fork(&site, "nope", None, "fresh").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = fork(&site, THEME, Some(9), "fresh").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Nothing was made for any of them.
    let (status, _) = site
        .call("GET", "/admin/api/themes/fresh/revisions", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
