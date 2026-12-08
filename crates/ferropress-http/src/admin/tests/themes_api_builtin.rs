//! The built-in theme's files over the admin routes (`docs/design/theme-editing.md`,
//! sections 3.2 and 3.7): never stored and edited only by forking, but readable, so the
//! theme list's "View files" opens its tree read-only. Its files are the ones a fork of it
//! copies, each unchanged; it has no draft, base or revisions to read instead.

use serde_json::json;

use super::themes_api::Site;
use super::*;
use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::builtin_files::builtin_files;

#[tokio::test]
async fn the_built_ins_files_read_as_a_fork_of_it_copies_them() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let shipped = builtin_files();

    for uri in [
        format!("/admin/api/themes/{DEFAULT_THEME}/files"),
        format!("/admin/api/themes/{DEFAULT_THEME}/files?from=live"),
    ] {
        let (status, listed) = site.call("GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {listed}");
        let files = listed["files"].as_array().unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
        assert_eq!(paths, shipped.paths().collect::<Vec<_>>(), "{uri}");
        assert!(paths.contains(&"theme.toml") && paths.contains(&"base.html"));
        for file in files {
            assert_eq!(file["status"], "unchanged", "{file}");
            let bytes = shipped.get(file["path"].as_str().unwrap()).unwrap();
            assert_eq!(file["size"], json!(bytes.len()), "{file}");
        }
    }

    // Each file reads as the built-in has it, the generated manifest included.
    let (status, base) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{DEFAULT_THEME}/files/base.html"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{base}");
    assert_eq!(base["encoding"], "utf8");
    assert_eq!(
        base["content"].as_str().unwrap().as_bytes(),
        shipped.get("base.html").unwrap()
    );
    let (_, manifest) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{DEFAULT_THEME}/files/theme.toml"),
            None,
        )
        .await;
    assert!(
        manifest["content"]
            .as_str()
            .unwrap()
            .contains(&format!("id = \"{DEFAULT_THEME}\"")),
        "{manifest}"
    );

    // It has nothing else to read: no draft, base or revision, and no other file.
    for from in ["draft", "base", "1"] {
        let (status, refused) = site
            .call(
                "GET",
                &format!("/admin/api/themes/{DEFAULT_THEME}/files?from={from}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{from}: {refused}");
        assert!(
            refused["error"].as_str().unwrap().contains("fork it"),
            "{refused}"
        );
    }
    let (status, _) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{DEFAULT_THEME}/files/assets/none.css"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Still not editable in place: a write is refused as before.
    let (status, refused) = site
        .call(
            "PUT",
            &format!("/admin/api/themes/{DEFAULT_THEME}/draft"),
            Some(json!({"draft_version": 0, "files": [{"path": "base.html", "content": "x"}]})),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {refused}");
}
