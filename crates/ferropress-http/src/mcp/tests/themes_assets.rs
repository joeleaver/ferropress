//! Images and fonts over MCP (`docs/design/theme-editing-surface.md`, section 7.2): written
//! as `content_base64`, read back as `encoding: "base64"` byte for byte, refused when
//! oversized, disallowed or mislabelled, and exported once, as a git binary patch that `git
//! apply` takes onto the theme's own folder (the export's `files` names them, with no copy).

use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferropress_serve::themes::stored::folder_hash;

use super::*;
use crate::admin::tests::themes_api::{Site, THEME, copy_dir};

const LOGO: &str = "assets/img/logo.png";
const FONT: &str = "assets/fonts/body.ttf";

/// A PNG (its signature, then bytes that are not UTF-8) and a TrueType font.
fn assets() -> (Vec<u8>, Vec<u8>) {
    let png = b"\x89PNG\r\n\x1a\n\xff\xfe\x00\x01 logo".to_vec();
    let ttf = [0u8, 1, 0, 0]
        .into_iter()
        .chain((0..=255u8).cycle().take(3000))
        .collect();
    (png, ttf)
}

#[tokio::test]
async fn an_image_and_a_font_round_trip_as_base64() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    let (png, ttf) = assets();
    let written = ok(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": 0, "files": [
            {"path": LOGO, "content_base64": STANDARD.encode(&png)},
            {"path": FONT, "content_base64": STANDARD.encode(&ttf)},
        ]}),
    )
    .await;
    assert_eq!(written["quick_check"]["errors"], json!([]), "{written}");
    for (path, bytes) in [(LOGO, &png), (FONT, &ttf)] {
        let file = ok(
            state,
            &admin,
            "read_theme_file",
            json!({"theme": t, "path": path, "from": "draft"}),
        )
        .await;
        assert_eq!(file["encoding"], "base64", "{file}");
        assert_eq!(
            &STANDARD.decode(file["content"].as_str().unwrap()).unwrap(),
            bytes,
            "{path} byte for byte"
        );
    }
    let version = written["draft_version"].as_u64().unwrap();
    let published = ok(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": version, "message": "Logo and font"}),
    )
    .await;
    assert_eq!(
        published["changes"]["added"],
        json!([FONT, LOGO]),
        "{published}"
    );
    let live = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": t, "path": FONT}),
    )
    .await;
    assert_eq!(
        STANDARD.decode(live["content"].as_str().unwrap()).unwrap(),
        ttf
    );

    // The diff shows each as sizes; the export carries each once, in its patch.
    let diff = ok(
        state,
        &admin,
        "diff_theme",
        json!({"theme": t, "from": "base", "to": "live"}),
    )
    .await;
    let logo = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == LOGO)
        .unwrap();
    assert_eq!(logo["binary"]["new_size"], png.len(), "{logo}");
    let export = ok(state, &admin, "export_theme_changes", json!({"theme": t})).await;
    // Each is in the patch whole, so `files` names it with its size but carries no copy.
    for file in export["files"].as_array().unwrap() {
        let size = if file["path"] == LOGO {
            png.len()
        } else {
            ttf.len()
        };
        assert_eq!(file["binary"], true, "{file}");
        assert_eq!(file["size"], size, "{file}");
        assert!(
            file["content"].is_null() && file["encoding"].is_null(),
            "{file}"
        );
    }

    let scratch = tempfile::tempdir().unwrap();
    let folder = scratch.path().join(THEME);
    copy_dir(&site.themes_dir.join(THEME), &folder);
    assert_eq!(
        folder_hash(&folder).unwrap(),
        export["base_hash"].as_str().unwrap()
    );
    let patch = scratch.path().join("export.patch");
    std::fs::write(&patch, export["patch"].as_str().unwrap()).unwrap();
    let out = Command::new("git")
        .args(["apply", patch.to_str().unwrap()])
        .current_dir(&folder)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        folder_hash(&folder).unwrap(),
        export["tree_hash"].as_str().unwrap()
    );
    assert_eq!(std::fs::read(folder.join(LOGO)).unwrap(), png);
    assert_eq!(std::fs::read(folder.join(FONT)).unwrap(), ttf);
}

#[tokio::test]
async fn an_oversized_disallowed_or_mislabelled_asset_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    let (png, _) = assets();
    let mut huge = png.clone();
    huge.resize(16 * 1024 * 1024 + 1, 0);
    for (path, bytes, check) in [
        ("assets/img/huge.png", huge, "asset-size"),
        ("assets/fonts/a.eot", png.clone(), "asset-type"),
        ("assets/fonts/a.woff2", png.clone(), "asset-content"),
    ] {
        let (is_error, answer) = call(
            &site.state,
            &admin,
            "write_theme_files",
            json!({"theme": THEME, "draft_version": 0, "files": [
                {"path": path, "content_base64": STANDARD.encode(&bytes)},
            ]}),
        )
        .await;
        assert!(is_error, "{path}: {answer}");
        assert_eq!(answer["error"], "invalid_input", "{answer}");
        assert!(
            answer["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["check"] == check && p["path"] == path),
            "{path}: {answer}"
        );
    }
}
