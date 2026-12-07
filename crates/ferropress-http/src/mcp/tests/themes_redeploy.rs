//! `rebase_theme` after a deploy that brings back files the site has already seen (a git
//! revert): with no target it rebases onto this server's older files, as an explicit
//! `onto_disk_base` does.

use super::*;
use crate::admin::tests::themes_api::{Site, THEME};
use crate::admin::tests::themes_api_redeploy::{assert_draft_on_v1, revert_deploy, summary_of};

#[tokio::test]
async fn rebase_theme_with_no_target_after_a_reverted_deploy_brings_the_files_in() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let reverted = revert_deploy(&site).await;

    let rebased = ok(&site.state, &admin, "rebase_theme", json!({"theme": THEME})).await;
    assert_eq!(
        rebased["onto_disk_base"],
        json!(reverted.v1_base),
        "{rebased}"
    );
    assert_eq!(rebased["merged"], json!(["home.html"]), "{rebased}");
    assert_eq!(rebased["conflicts"], json!([]), "{rebased}");
    assert_draft_on_v1(&site, &reverted).await;

    // Discarded, then rebased with the base given explicitly: the same draft.
    let version = rebased["draft_version"].as_u64().unwrap();
    ok(
        &site.state,
        &admin,
        "discard_theme_draft",
        json!({"theme": THEME, "draft_version": version}),
    )
    .await;
    assert_eq!(summary_of(&site).await["draft"], json!(null));
    let explicit = ok(
        &site.state,
        &admin,
        "rebase_theme",
        json!({"theme": THEME, "onto_disk_base": reverted.v1_base}),
    )
    .await;
    assert_eq!(
        explicit["onto_disk_base"],
        json!(reverted.v1_base),
        "{explicit}"
    );
    assert_eq!(explicit["merged"], json!(["home.html"]), "{explicit}");
    assert_draft_on_v1(&site, &reverted).await;
}

#[tokio::test]
async fn rebase_theme_with_no_target_on_the_newest_files_stays_on_the_live_revision() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    assert_eq!(summary_of(&site).await["base"]["this_server"], "newest");

    let rebased = ok(&site.state, &admin, "rebase_theme", json!({"theme": THEME})).await;
    assert_eq!(rebased["onto_disk_base"], json!(null), "{rebased}");
    assert_eq!(rebased["merged"], json!([]), "{rebased}");
}

#[tokio::test]
async fn rebase_theme_onto_live_after_a_reverted_deploy_stays_on_the_live_revision() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let reverted = revert_deploy(&site).await;

    // Both targets at once is refused, naming the field.
    let (is_error, both) = call(
        &site.state,
        &admin,
        "rebase_theme",
        json!({"theme": THEME, "onto_live": true, "onto_disk_base": reverted.v1_base}),
    )
    .await;
    assert!(is_error, "{both}");
    assert_eq!(
        (both["error"].as_str(), both["field"].as_str()),
        (Some("invalid_input"), Some("onto_live")),
        "{both}"
    );

    let rebased = ok(
        &site.state,
        &admin,
        "rebase_theme",
        json!({"theme": THEME, "onto_live": true}),
    )
    .await;
    assert_eq!(rebased["onto_disk_base"], json!(null), "{rebased}");
    assert_eq!(rebased["merged"], json!([]), "{rebased}");
}
