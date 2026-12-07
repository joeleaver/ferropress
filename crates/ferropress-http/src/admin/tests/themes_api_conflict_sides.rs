//! `GET /admin/api/themes/{id}/conflicts`: each conflicted file's base, ours and theirs, for
//! the three-pane conflict view. A deploy's conflict with live, the draft's own once it is
//! rebased (ours is then the draft's version), and a theme without stored revisions. An
//! editor's refusal is in `themes_api`'s `every_route`.

use serde_json::json;

use super::themes_api::{Site, THEME, TITLE_LINE};
use super::*;

/// The one conflicted file's `[base, ours, theirs]` contents (null where absent).
async fn sides(site: &Site) -> (String, [serde_json::Value; 3]) {
    let (status, body) = site
        .call("GET", &format!("/admin/api/themes/{THEME}/conflicts"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{body}");
    let f = &files[0];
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

#[tokio::test]
async fn a_theme_without_stored_revisions_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (status, body) = site
        .call("GET", "/admin/api/themes/no-such-theme/conflicts", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
