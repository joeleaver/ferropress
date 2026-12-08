//! Themes as zip archives over MCP (`docs/design/theme-editing-surface.md`, section 7.2):
//! `import_theme` makes a new store-owned theme from a base64 archive, refusing a broken
//! one with its `field`; `export_theme_changes` with `format: "zip"` gives the changes or
//! the whole theme as one, which `import_theme` takes back on another site as the same
//! tree, its image intact. The admin routes' cases are in `admin::tests::themes_api_zip`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::themes_refusals::refusal;
use super::*;
use crate::admin::tests::themes_api::{Site, THEME};
use crate::admin::tests::themes_api_zip::{PNG, theme_zip};

#[tokio::test]
async fn import_theme_makes_a_store_owned_theme_from_a_base64_archive() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let zip = STANDARD.encode(theme_zip("harbor", None));
    let imported = ok(
        &site.state,
        &admin,
        "import_theme",
        json!({"zip_base64": zip, "message": "From an agent"}),
    )
    .await;
    assert_eq!(imported["id"], "harbor", "{imported}");
    assert_eq!(imported["folder"], json!(null), "{imported}");
    assert_eq!(imported["revision"]["source"], "import", "{imported}");
    assert_eq!(
        imported["revision"]["message"], "From an agent",
        "{imported}"
    );
    assert_eq!(
        imported["revision"]["via_token"]["name"], "test",
        "{imported}"
    );

    let logo = ok(
        &site.state,
        &admin,
        "read_theme_file",
        json!({"theme": "harbor", "path": "assets/img/logo.png"}),
    )
    .await;
    assert_eq!(
        STANDARD.decode(logo["content"].as_str().unwrap()).unwrap(),
        PNG
    );

    // The same archive again: the id is taken now.
    let taken = refusal(
        &site.state,
        &admin,
        "import_theme",
        json!({"zip_base64": zip}),
    )
    .await;
    assert_eq!(
        (taken["error"].as_str(), taken["field"].as_str()),
        (Some("invalid_input"), Some("theme.toml")),
        "{taken}"
    );
    for (args, field) in [
        (json!({"zip_base64": "not base64!"}), "zip_base64"),
        (
            json!({"zip_base64": STANDARD.encode(b"not a zip")}),
            "archive",
        ),
    ] {
        let bad = refusal(&site.state, &admin, "import_theme", args).await;
        assert_eq!(bad["error"], "invalid_input", "{bad}");
        assert_eq!(bad["field"], field, "{bad}");
    }
}

#[tokio::test]
async fn a_zip_export_imports_back_on_another_site_as_the_same_tree() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let written = ok(
        &site.state,
        &admin,
        "write_theme_files",
        json!({"theme": THEME, "draft_version": 0, "files": [
            {"path": "assets/img/logo.png", "content_base64": STANDARD.encode(PNG)},
        ]}),
    )
    .await;
    let version = written["draft_version"].as_u64().unwrap();
    let published = ok(
        &site.state,
        &admin,
        "publish_theme",
        json!({"theme": THEME, "draft_version": version, "message": "Add a logo"}),
    )
    .await;

    let changes = ok(
        &site.state,
        &admin,
        "export_theme_changes",
        json!({"theme": THEME, "format": "zip"}),
    )
    .await;
    assert_eq!(changes["scope"], "changes", "{changes}");
    assert_eq!(
        changes["paths"],
        json!(["assets/img/logo.png"]),
        "{changes}"
    );
    assert_eq!(changes["deleted"], json!([]), "{changes}");
    assert_eq!(changes["tree_hash"], published["tree_hash"], "{changes}");

    let whole = ok(
        &site.state,
        &admin,
        "export_theme_changes",
        json!({"theme": THEME, "format": "zip", "scope": "theme"}),
    )
    .await;
    assert_eq!(whole["scope"], "theme", "{whole}");
    assert_eq!(whole["revision"], 2, "{whole}");

    let other_dir = tempfile::tempdir().unwrap();
    let (other_store, other) = crate::admin::tests::boot(other_dir.path());
    let other_admin = token_for(&other_store, "ada", "administrator").await;
    let imported = ok(
        &other,
        &other_admin,
        "import_theme",
        json!({"zip_base64": whole["zip_base64"]}),
    )
    .await;
    assert_eq!(imported["id"], THEME, "{imported}");
    assert_eq!(
        imported["revision"]["tree_hash"], published["tree_hash"],
        "{imported}"
    );

    // A patch is always the changes; an unknown format or scope is refused by field.
    for (args, field) in [
        (json!({"theme": THEME, "scope": "theme"}), "scope"),
        (json!({"theme": THEME, "format": "tar"}), "format"),
        (
            json!({"theme": THEME, "format": "zip", "scope": "all"}),
            "scope",
        ),
    ] {
        let bad = refusal(&site.state, &admin, "export_theme_changes", args).await;
        assert_eq!(bad["error"], "invalid_input", "{bad}");
        assert_eq!(bad["field"], field, "{bad}");
    }
}

/// Both arms of `export_theme_changes` go through its size limit: an answer exactly at the
/// limit is given, one byte under it is refused, pointing at the admin's download.
#[tokio::test]
async fn a_zip_export_over_the_answer_limit_is_refused_as_a_patch_is() {
    use crate::admin::AdminError;
    use crate::mcp::themes::history::export_answer;

    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let written = ok(
        &site.state,
        &admin,
        "write_theme_files",
        json!({"theme": THEME, "draft_version": 0, "files": [
            {"path": "assets/img/logo.png", "content_base64": STANDARD.encode(PNG)},
        ]}),
    )
    .await;
    let version = written["draft_version"].as_u64().unwrap();
    ok(
        &site.state,
        &admin,
        "publish_theme",
        json!({"theme": THEME, "draft_version": version, "message": "Add a logo"}),
    )
    .await;
    let who = crate::admin::api_tokens::service::authenticate(&site.state, &admin)
        .await
        .expect("the token authenticates");

    for (format, scope) in [
        (Some("zip"), Some("theme")),
        (Some("zip"), None),
        (None, None),
    ] {
        let answer = |limit| export_answer(&site.state, &who, THEME, None, format, scope, limit);
        let whole = answer(usize::MAX).await.expect("no limit");
        let size = serde_json::to_vec(&whole).unwrap().len();
        assert!(answer(size).await.is_ok(), "{format:?} {scope:?} at {size}");
        let Err(AdminError::BadRequest(message)) = answer(size - 1).await else {
            panic!("{format:?} {scope:?}: one byte over the limit is not refused");
        };
        assert!(
            message.contains(&format!("/admin/api/themes/{THEME}/export")),
            "{message}"
        );
    }
}
