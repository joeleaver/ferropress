//! A deploy that brings back files the site has already seen (a git revert): nothing goes
//! live (`base.this_server` is "older"), and a rebase with no target brings those files into
//! the draft, exactly as an explicit `onto_disk_base` does. Any other state (a waiting
//! deploy included) keeps the live revision as the default target, and `onto_live` asks
//! for it whatever the state.

use serde_json::json;

use super::themes_api::{Site, THEME};
use super::*;

/// What a test needs after [`revert_deploy`]: the first deploy's `home.html`, the second's,
/// and the first deploy's base hash (this server's files once reverted).
pub(crate) struct Reverted {
    pub v1_home: String,
    pub v2_home: String,
    pub v1_base: String,
}

/// The theme's entry in the theme list.
pub(crate) async fn summary_of(site: &Site) -> serde_json::Value {
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == THEME)
        .unwrap()
        .clone()
}

/// A file of the theme as `from` ("live" or "draft") holds it.
pub(crate) async fn file_at(site: &Site, from: &str, path: &str) -> String {
    let (status, file) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{THEME}/files/{path}?from={from}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    file["content"].as_str().unwrap().to_owned()
}

/// Deploy v1 (the boot), publish a live edit of `base.html`, deploy v2 (a changed
/// `home.html`, merged under the edit at once), then deploy v1 again. Asserts the hold: this
/// server's files are "older", and the live revision still serves v2's `home.html`.
pub(crate) async fn revert_deploy(site: &Site) -> Reverted {
    let v1_base = summary_of(site).await["base"]["newest"]
        .as_str()
        .unwrap()
        .to_owned();
    let edited = site.base_with_title("<title>edited</title>").await;
    let v = site.write_base(0, &edited).await;
    let (status, body) = site.publish(v, "live edit").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let v1_home = file_at(site, "live", "home.html").await;
    let v2_home = format!("{v1_home}\n{{# deployed in v2 #}}\n");
    site.write_folder_file("home.html", &v2_home);
    site.check_folders().await;
    assert_eq!(file_at(site, "live", "home.html").await, v2_home);
    assert_eq!(summary_of(site).await["base"]["this_server"], "newest");

    site.write_folder_file("home.html", &v1_home);
    site.check_folders().await;
    let summary = summary_of(site).await;
    assert_eq!(summary["base"]["this_server"], "older", "{summary}");
    assert_eq!(
        summary["base"]["this_server_base"],
        json!(v1_base),
        "{summary}"
    );
    assert_eq!(file_at(site, "live", "home.html").await, v2_home);
    Reverted {
        v1_home,
        v2_home,
        v1_base,
    }
}

/// The draft, after a rebase onto the reverted files, holds v1's `home.html` and keeps the
/// live edit; the live revision is untouched.
pub(crate) async fn assert_draft_on_v1(site: &Site, reverted: &Reverted) {
    assert_eq!(file_at(site, "draft", "home.html").await, reverted.v1_home);
    assert!(
        file_at(site, "draft", "base.html")
            .await
            .contains("<title>edited</title>")
    );
    assert_eq!(file_at(site, "live", "home.html").await, reverted.v2_home);
}

#[tokio::test]
async fn a_rebase_with_no_target_after_a_reverted_deploy_brings_the_files_in() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let reverted = revert_deploy(&site).await;

    let (status, rebased) = site
        .call("POST", &format!("/admin/api/themes/{THEME}/rebase"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{rebased}");
    assert_eq!(
        rebased["onto_disk_base"],
        json!(reverted.v1_base),
        "{rebased}"
    );
    assert_eq!(rebased["merged"], json!(["home.html"]), "{rebased}");
    assert_eq!(rebased["conflicts"], json!([]), "{rebased}");
    assert_draft_on_v1(&site, &reverted).await;
    let summary = summary_of(&site).await;
    assert_eq!(
        summary["draft"]["chosen_base"],
        json!(reverted.v1_base),
        "{summary}"
    );

    // Publishing it makes the reverted files the newest base, and live serves them.
    let version = rebased["draft_version"].as_u64().unwrap();
    let (status, body) = site.publish(version, "take the revert").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(file_at(&site, "live", "home.html").await, reverted.v1_home);
    let summary = summary_of(&site).await;
    assert_eq!(summary["base"]["this_server"], "newest", "{summary}");
}

#[tokio::test]
async fn a_rebase_with_no_target_on_the_newest_files_stays_on_the_live_revision() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let edited = site.base_with_title("<title>edited</title>").await;
    let v = site.write_base(0, &edited).await;
    assert_eq!(site.publish(v, "live edit").await.0, StatusCode::OK);
    assert_eq!(summary_of(&site).await["base"]["this_server"], "newest");

    let (status, rebased) = site
        .call("POST", &format!("/admin/api/themes/{THEME}/rebase"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{rebased}");
    assert_eq!(rebased["onto_disk_base"], json!(null), "{rebased}");
    assert_eq!(rebased["merged"], json!([]), "{rebased}");
    let summary = summary_of(&site).await;
    assert_eq!(summary["draft"]["chosen_base"], json!(null), "{summary}");
    assert_eq!(summary["draft"]["changed_paths"], json!([]), "{summary}");
}

#[tokio::test]
async fn an_explicit_disk_base_after_a_reverted_deploy_still_brings_the_files_in() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let reverted = revert_deploy(&site).await;

    let (status, rebased) = site
        .call(
            "POST",
            &format!("/admin/api/themes/{THEME}/rebase"),
            Some(json!({"onto_disk_base": reverted.v1_base})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rebased}");
    assert_eq!(
        rebased["onto_disk_base"],
        json!(reverted.v1_base),
        "{rebased}"
    );
    assert_eq!(rebased["merged"], json!(["home.html"]), "{rebased}");
    assert_draft_on_v1(&site, &reverted).await;
}

#[tokio::test]
async fn a_rebase_with_no_target_while_a_deploy_waits_takes_the_deploy_not_older_files() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let v1_base_html = file_at(&site, "live", "base.html").await;

    // A live edit of the title line, then a deploy changing the same line: it waits.
    let ours = site.base_with_title("<title>ours</title>").await;
    let v = site.write_base(0, &ours).await;
    assert_eq!(site.publish(v, "ours").await.0, StatusCode::OK);
    let theirs = ours.replace("<title>ours</title>", "<title>theirs</title>");
    site.write_folder_file("base.html", &theirs);
    site.check_folders().await;
    // This instance then has the first files again (an old image in a rolling deploy).
    site.write_folder_file("base.html", &v1_base_html);
    site.check_folders().await;
    let summary = summary_of(&site).await;
    assert_eq!(summary["base"]["status"], "conflict", "{summary}");
    assert_eq!(summary["base"]["this_server"], "older", "{summary}");
    let waiting = summary["pending_rebase"]["onto"].clone();

    // The draft goes onto the waiting deploy, as before: its conflict, its base.
    let (status, rebased) = site.call("POST", &format!("{t}/rebase"), None).await;
    assert_eq!(status, StatusCode::OK, "{rebased}");
    assert_eq!(rebased["onto_disk_base"], json!(null), "{rebased}");
    assert_eq!(rebased["conflicts"][0]["path"], "base.html", "{rebased}");
    let summary = summary_of(&site).await;
    assert_eq!(summary["draft"]["base"], waiting, "{summary}");
    assert_eq!(summary["draft"]["chosen_base"], json!(null), "{summary}");
}

#[tokio::test]
async fn onto_live_after_a_reverted_deploy_stays_on_the_live_revision() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let reverted = revert_deploy(&site).await;
    let rebase = format!("/admin/api/themes/{THEME}/rebase");

    // Both targets at once is refused, naming the field.
    let (status, body) = site
        .call(
            "POST",
            &rebase,
            Some(json!({"onto_disk_base": reverted.v1_base, "onto_live": true})),
        )
        .await;
    assert_eq!(
        (status, body["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("onto_live")),
        "{body}"
    );

    let (status, rebased) = site
        .call("POST", &rebase, Some(json!({"onto_live": true})))
        .await;
    assert_eq!(status, StatusCode::OK, "{rebased}");
    assert_eq!(rebased["onto_disk_base"], json!(null), "{rebased}");
    assert_eq!(rebased["merged"], json!([]), "{rebased}");
    assert_eq!(file_at(&site, "draft", "home.html").await, reverted.v2_home);
    let summary = summary_of(&site).await;
    assert_eq!(summary["draft"]["chosen_base"], json!(null), "{summary}");
}
