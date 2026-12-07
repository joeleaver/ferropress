//! The theme-editing routes' refusals: a stale draft, a deploy waiting for its rebase (and
//! resolving it), a tree the gate fails, and bad request values, each with its status,
//! `field` and `problems`.

use serde_json::json;

use super::themes_api::{Site, THEME, TITLE_LINE};
use super::*;

#[tokio::test]
async fn a_stale_draft_version_is_a_conflict_on_write_and_publish() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let one = site.base_with_title("<title>one</title>").await;
    let v1 = site.write_base(0, &one).await;
    let two = site.base_with_title("<title>two</title>").await;
    let v2 = site.write_base(v1, &two).await;

    // Another tab still holds v1: its write and its publish are both refused.
    let (status, body) = site
        .call(
            "PUT",
            &format!("{t}/draft"),
            Some(json!({"draft_version": v1, "files": [{"path": "base.html", "content": one}]})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = site.publish(v1, "stale").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"].as_str().is_some_and(|m| !m.is_empty()),
        "{body}"
    );

    // The current version publishes.
    let (status, body) = site.publish(v2, "current").await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The theme's entry in the theme list.
async fn summary_of(site: &Site) -> serde_json::Value {
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == THEME)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn a_conflicting_deploy_holds_publishing_until_the_draft_is_rebased_and_resolved() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");

    // A live edit of the title line, then a deploy that changes the same line.
    let ours = site.base_with_title("<title>ours</title>").await;
    let v = site.write_base(0, &ours).await;
    let (status, body) = site.publish(v, "ours").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let theirs = ours.replace("<title>ours</title>", "<title>theirs</title>");
    site.write_folder_file("base.html", &theirs);
    site.check_folders().await;

    // The deploy waits for a person, and says so.
    let minimal = summary_of(&site).await;
    assert_eq!(
        minimal["pending_rebase"]["conflicts"],
        json!(["base.html"]),
        "{minimal}"
    );
    let (_, page) = site.call("GET", &format!("{t}/revisions"), None).await;
    assert_eq!(
        page["pending_deploy"]["conflicts"],
        json!(["base.html"]),
        "{page}"
    );

    // A draft can't publish past it: 409. It sits on the older files.
    let other = ours.replace("</head>", "<meta name=x content=y>\n</head>");
    let v = site.write_base(0, &other).await;
    let (status, body) = site.publish(v, "past the deploy").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let onto = minimal["pending_rebase"]["onto"]
        .as_str()
        .unwrap()
        .to_owned();
    let summary = summary_of(&site).await;
    assert_ne!(summary["draft"]["base"], json!(onto), "{summary}");

    // Rebase the draft onto the deploy: base.html conflicts.
    let (status, rebased) = site.call("POST", &format!("{t}/rebase"), None).await;
    assert_eq!(status, StatusCode::OK, "{rebased}");
    let conflicts: Vec<&str> = rebased["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(conflicts, ["base.html"], "{rebased}");
    let version = rebased["draft_version"].as_u64().unwrap();
    // The draft now sits on the deploy's files, while the deploy still waits.
    let summary = summary_of(&site).await;
    assert_eq!(summary["draft"]["base"], json!(onto), "{summary}");
    assert_eq!(summary["pending_rebase"]["onto"], json!(onto), "{summary}");
    let (_, files) = site
        .call("GET", &format!("{t}/files?from=draft"), None)
        .await;
    let base = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "base.html")
        .unwrap();
    assert_eq!(base["status"], "conflict");

    // An unconflicted path, or a keep that is neither side, is refused.
    let (status, body) = site
        .call(
            "POST",
            &format!("{t}/draft/resolve"),
            Some(json!({"draft_version": version, "resolutions": [{"path": "base.html", "keep": "both"}]})),
        )
        .await;
    assert_eq!(
        (status, body["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("keep")),
        "{body}"
    );
    let (status, body) = site
        .call(
            "POST",
            &format!("{t}/draft/resolve"),
            Some(json!({"draft_version": version, "resolutions": [{"path": "home.html", "keep": "ours"}]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Take theirs: nothing is left to resolve, and the draft publishes.
    let (status, resolved) = site
        .call(
            "POST",
            &format!("{t}/draft/resolve"),
            Some(json!({"draft_version": version, "resolutions": [{"path": "base.html", "keep": "theirs"}]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["conflicts"], json!([]));
    let (status, body) = site
        .publish(
            resolved["draft_version"].as_u64().unwrap(),
            "take the deploy",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, live) = site
        .call("GET", &format!("{t}/files/base.html"), None)
        .await;
    assert!(
        live["content"]
            .as_str()
            .unwrap()
            .contains("<title>theirs</title>")
    );
}

#[tokio::test]
async fn a_tree_that_fails_the_gate_is_reported_and_refused_with_its_problems() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let broken = site.base_with_title("<title>{% if %}</title>").await;

    // The write lands, and its quick check names the file and line.
    let (status, written) = site
        .call(
            "PUT",
            &format!("{t}/draft"),
            Some(json!({"draft_version": 0, "files": [{"path": "base.html", "content": broken}]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    let errors = written["quick_check"]["errors"].as_array().unwrap();
    assert!(!errors.is_empty(), "{written}");
    assert!(errors.iter().any(|e| e["path"] == "base.html"), "{written}");

    // Validate: 200, not ok, with problems.
    let (status, validation) = site.call("POST", &format!("{t}/validate"), None).await;
    assert_eq!(status, StatusCode::OK, "{validation}");
    assert_eq!(validation["ok"], false);
    assert!(!validation["problems"].as_array().unwrap().is_empty());
    // Live still validates.
    let (_, validation) = site
        .call("POST", &format!("{t}/validate?from=live"), None)
        .await;
    assert_eq!(validation["ok"], true, "{validation}");

    // Publish: 400 with the gate's problems; live keeps serving.
    let version = written["draft_version"].as_u64().unwrap();
    let (status, body) = site.publish(version, "broken").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let problems = body["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p["severity"] == "error" && p["path"] == "base.html"),
        "{body}"
    );
    let (_, live) = site
        .call("GET", &format!("{t}/files/base.html"), None)
        .await;
    assert!(live["content"].as_str().unwrap().contains(TITLE_LINE));
}

#[tokio::test]
async fn bad_request_values_name_their_field() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let refused = |uri: String, method: &'static str, body: Option<serde_json::Value>| {
        let site = &site;
        async move {
            let (status, reply) = site.call(method, &uri, body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {uri}: {reply}");
            reply["field"].as_str().map(str::to_owned)
        }
    };
    let field = |f: &str| Some(f.to_owned());

    assert_eq!(
        refused(format!("{t}/files?from=head"), "GET", None).await,
        field("from")
    );
    assert_eq!(
        refused(format!("{t}/files?from=other@2"), "GET", None).await,
        field("from")
    );
    assert_eq!(
        refused(format!("{t}/diff?from=live"), "GET", None).await,
        field("to")
    );
    assert_eq!(
        refused(format!("{t}/diff?from=0&to=live"), "GET", None).await,
        field("from")
    );
    assert_eq!(
        refused(format!("{t}/revisions?limit=0"), "GET", None).await,
        field("limit")
    );
    assert_eq!(
        refused(format!("{t}/revisions?limit=x"), "GET", None).await,
        field("limit")
    );
    assert_eq!(
        refused(format!("{t}/revisions?source=cron"), "GET", None).await,
        field("source")
    );
    assert_eq!(
        refused(format!("{t}/draft"), "DELETE", None).await,
        field("draft_version")
    );
    assert_eq!(
        refused(
            format!("{t}/revert"),
            "POST",
            Some(json!({"to": 1, "mode": "loose"}))
        )
        .await,
        field("mode")
    );
    // A file must say exactly one thing.
    assert_eq!(
        refused(
            format!("{t}/draft"),
            "PUT",
            Some(json!({"draft_version": 0, "files": [{"path": "a.html", "content": "x", "delete": true}]})),
        )
        .await,
        field("a.html")
    );
    assert_eq!(
        refused(
            format!("{t}/draft"),
            "PUT",
            Some(json!({"draft_version": 0, "files": [{"path": "a.png", "content_base64": "!!"}]})),
        )
        .await,
        field("a.png")
    );

    // A theme or revision that isn't there is a 404 with a message.
    let (status, body) = site
        .call("GET", "/admin/api/themes/nope/revisions", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap().contains("nope"), "{body}");
    let (status, body) = site.call("GET", &format!("{t}/revisions/99"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // A missing file says which state it was looked for in, as a person names it.
    let (status, body) = site
        .call("GET", &format!("{t}/files/nope.html?from=1"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(
        body["error"].as_str().unwrap().ends_with("as of r1"),
        "{body}"
    );
    let (_, body) = site
        .call("GET", &format!("{t}/files/nope.html?from=base"), None)
        .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .ends_with("as of the base of live"),
        "{body}"
    );
}
