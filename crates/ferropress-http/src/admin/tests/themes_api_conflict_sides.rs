//! `GET /admin/api/themes/{id}/conflicts`: each conflicted file's base, ours and theirs, for
//! the three-pane conflict view. A deploy's conflict with live, the draft's own once it is
//! rebased (ours is then the draft's version), one resolved there (listed with how, and
//! resolvable again), the proposed line merge, and a theme without stored revisions. An
//! editor's refusal is in `themes_api`'s `every_route`.

use serde_json::json;

use super::themes_api::{Site, THEME, TITLE_LINE};
use super::*;

/// The one conflicted file, as the route answers it.
async fn the_file(site: &Site) -> serde_json::Value {
    let (status, body) = site
        .call("GET", &format!("/admin/api/themes/{THEME}/conflicts"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{body}");
    files[0].clone()
}

/// The one conflicted file's `[base, ours, theirs]` contents (null where absent).
async fn sides(site: &Site) -> (String, [serde_json::Value; 3]) {
    let f = &the_file(site).await;
    let body = f;
    assert_eq!(f["path"], "base.html", "{body}");
    for side in ["base", "ours", "theirs"] {
        assert_eq!(f[side]["encoding"], "utf8", "{body}");
        assert_eq!(
            f[side]["size"].as_u64().unwrap() as usize,
            f[side]["content"].as_str().unwrap().len(),
            "{body}"
        );
    }
    (
        f["origin"].as_str().unwrap().to_owned(),
        [
            f["base"]["content"].clone(),
            f["ours"]["content"].clone(),
            f["theirs"]["content"].clone(),
        ],
    )
}

#[tokio::test]
async fn each_conflicted_file_answers_its_base_ours_and_theirs() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");

    // Nothing conflicts yet.
    let (status, body) = site.call("GET", &format!("{t}/conflicts"), None).await;
    assert_eq!((status, &body), (StatusCode::OK, &json!({"files": []})));

    // A live edit of the title line, then a deploy that changes the same line.
    let original = site.base_with_title(TITLE_LINE).await;
    let ours = site.base_with_title("<title>ours</title>").await;
    let v = site.write_base(0, &ours).await;
    let (status, body) = site.publish(v, "ours").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let theirs = ours.replace("<title>ours</title>", "<title>theirs</title>");
    site.write_folder_file("base.html", &theirs);
    site.check_folders().await;

    let (origin, [b, o, th]) = sides(&site).await;
    assert_eq!(origin, "deploy");
    assert_eq!((b, o, th), (json!(original), json!(ours), json!(theirs)));

    // A draft that edits the line again, rebased onto the deploy: the draft holds the
    // conflict, and ours is the draft's version.
    let drafted = ours.replace("<title>ours</title>", "<title>drafted</title>");
    site.write_base(0, &drafted).await;
    let (status, body) = site.call("POST", &format!("{t}/rebase"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (origin, [b, o, th]) = sides(&site).await;
    assert_eq!(origin, "draft");
    assert_eq!((b, o, th), (json!(original), json!(drafted), json!(theirs)));
}

/// A deploy and a draft that both change the title line, rebased: the draft holds the
/// conflict. Answers the draft's version and the drafted file.
async fn a_held_title_conflict(site: &Site) -> (u64, String) {
    let t = format!("/admin/api/themes/{THEME}");
    let ours = site.base_with_title("<title>ours</title>").await;
    let v = site.write_base(0, &ours).await;
    assert_eq!(site.publish(v, "ours").await.0, StatusCode::OK);
    site.write_folder_file(
        "base.html",
        &ours.replace("<title>ours</title>", "<title>theirs</title>"),
    );
    site.check_folders().await;
    let drafted = ours.replace("<title>ours</title>", "<title>drafted</title>");
    site.write_base(0, &drafted).await;
    let (status, body) = site.call("POST", &format!("{t}/rebase"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (body["draft_version"].as_u64().unwrap(), drafted)
}

#[tokio::test]
async fn a_text_conflict_comes_with_its_proposed_merge() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    a_held_title_conflict(&site).await;

    // Both changed the title line: the proposal marks it, and keeps every other line.
    let f = the_file(&site).await;
    assert_eq!(f["resolved"], json!(null), "{f}");
    assert_eq!(f["merged"]["conflicts"], 1, "{f}");
    let merged = f["merged"]["content"].as_str().unwrap();
    let ours = f["ours"]["content"].as_str().unwrap();
    let theirs = f["theirs"]["content"].as_str().unwrap();
    let (at, _) = ours
        .split_inclusive('\n')
        .enumerate()
        .find(|(_, l)| l.contains("<title>drafted</title>"))
        .unwrap();
    let ours_line = ours.split_inclusive('\n').nth(at).unwrap();
    let theirs_line = theirs.split_inclusive('\n').nth(at).unwrap();
    let expected: String = ours
        .split_inclusive('\n')
        .enumerate()
        .map(|(i, l)| {
            if i == at {
                format!("<<<<<<< ours\n{ours_line}=======\n{theirs_line}>>>>>>> theirs\n")
            } else {
                l.to_owned()
            }
        })
        .collect();
    assert_eq!(merged, expected, "{f}");
}

#[tokio::test]
async fn a_resolved_conflict_stays_listed_and_resolves_again() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let (version, drafted) = a_held_title_conflict(&site).await;
    let resolve = |version: u64, keep: &'static str| json!({"draft_version": version, "resolutions": [{"path": "base.html", "keep": keep}]});

    let (status, body) = site
        .call(
            "POST",
            &format!("{t}/draft/resolve"),
            Some(resolve(version, "theirs")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["conflicts"], json!([]), "{body}");
    let f = the_file(&site).await;
    assert_eq!(
        (f["origin"].as_str(), f["resolved"].as_str()),
        (Some("draft"), Some("theirs")),
        "{f}"
    );
    assert_eq!(f["ours"]["content"], json!(drafted), "{f}");

    // Back to ours: the draft's own edit, exactly.
    let version = body["draft_version"].as_u64().unwrap();
    let (status, body) = site
        .call(
            "POST",
            &format!("{t}/draft/resolve"),
            Some(resolve(version, "ours")),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(the_file(&site).await["resolved"], "ours");
    let (_, file) = site
        .call("GET", &format!("{t}/files/base.html?from=draft"), None)
        .await;
    assert_eq!(file["content"], json!(drafted), "{file}");
}

#[tokio::test]
async fn a_theme_without_stored_revisions_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (status, body) = site
        .call("GET", "/admin/api/themes/no-such-theme/conflicts", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
