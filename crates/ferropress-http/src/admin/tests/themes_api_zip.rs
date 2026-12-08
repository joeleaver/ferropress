//! Themes as zip archives through the admin routes (`docs/design/theme-editing-surface.md`,
//! sections 7.1 and 8.1): `POST /admin/api/themes/import` makes a new store-owned theme
//! the site serves, refusing a hostile, broken or clashing archive without storing
//! anything; `GET …/export?format=zip` downloads the changes or the whole theme, which
//! imports back into another site as the same tree, images included; an Editor may do
//! neither. The archive format's own refusals (every hostile shape) are unit-tested in
//! `ferropress_serve::themes::archive`.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value as Json, json};

use super::themes_api::{Site, THEME};
use super::*;
use crate::admin::session;
use crate::admin::themes::service;
use ferropress_serve::themes::archive::pack;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;

/// A small PNG: its signature, then bytes that are not UTF-8.
pub(crate) const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

/// The line the imported theme's `base.html` carries, to find it in a render.
const MARKER: &str = "<meta name=\"imported-from\" content=\"zip\">";

/// The bundled example theme's files, `path → bytes`, sorted by path.
fn example_files() -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
                out.push((rel.replace('\\', "/"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.sort();
    files
}

/// The example theme's files re-declared as theme `id` (named `Theme <id>`), with `edit`
/// applied to each text file's content by path.
fn example_as(id: &str, edit: impl Fn(&str, String) -> String) -> Vec<(String, Vec<u8>)> {
    example_files()
        .into_iter()
        .map(|(path, bytes)| {
            if !path.ends_with(".toml") && !path.ends_with(".html") {
                return (path, bytes);
            }
            let mut text = String::from_utf8(bytes).unwrap();
            if path == "theme.toml" {
                text = text
                    .replace("id = \"minimal\"", &format!("id = \"{id}\""))
                    .replace(
                        "name = \"Minimal (example theme)\"",
                        &format!("name = \"Theme {id}\""),
                    );
            }
            let text = edit(&path, text);
            (path, text.into_bytes())
        })
        .collect()
}

/// A zip of `files`, inside folder `folder` if given.
fn zip_of(files: &[(String, Vec<u8>)], folder: Option<&str>) -> Vec<u8> {
    pack(
        files.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
        folder,
        "",
    )
    .unwrap()
}

/// A zip of the example theme re-declared as theme `id`, its `base.html` carrying
/// [`MARKER`] and an image added at `assets/img/logo.png`, inside folder `folder` if given.
pub(crate) fn theme_zip(id: &str, folder: Option<&str>) -> Vec<u8> {
    let mut files = example_as(id, |path, text| match path {
        "base.html" => text.replacen("<head>", &format!("<head>\n{MARKER}"), 1),
        _ => text,
    });
    files.push(("assets/img/logo.png".to_owned(), PNG.to_vec()));
    zip_of(&files, folder)
}

/// POST `archive` to the import route with `cookie`: the status and the JSON answer.
pub(crate) async fn import_as(
    state: &AppState,
    cookie: &str,
    query: &str,
    archive: Vec<u8>,
) -> (StatusCode, Json) {
    let resp = router(state.clone())
        .oneshot(
            Request::post(format!("/admin/api/themes/import{query}"))
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/zip")
                .body(Body::from(archive))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// GET `uri` with `cookie`: status, headers and the body's bytes.
async fn download(
    state: &AppState,
    cookie: &str,
    uri: &str,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let resp = router(state.clone())
        .oneshot(
            Request::get(uri)
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

/// The ids of the themes the admin lists.
async fn theme_ids(state: &AppState, cookie: &str) -> Vec<String> {
    let (status, themes) = send(state, "GET", "/admin/api/themes", cookie, None).await;
    assert_eq!(status, StatusCode::OK, "{themes}");
    themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn an_imported_theme_is_stored_served_and_rendered() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (status, imported) = import_as(
        &site.state,
        &site.cookie,
        "?message=From%20the%20zip",
        theme_zip("harbor", Some("harbor-main")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(imported["id"], "harbor");
    assert_eq!(imported["name"], "Theme harbor");
    assert_eq!(imported["folder"], "harbor-main");
    assert_eq!(imported["ignored"], json!([]));
    assert_eq!(imported["revision"]["number"], 1);
    assert_eq!(imported["revision"]["source"], "import");
    assert_eq!(imported["revision"]["message"], "From the zip");

    // It is listed as a theme that lives only in the store, its history starting at r1.
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    let harbor = themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "harbor")
        .expect("listed")
        .clone();
    assert_eq!(harbor["kind"], "store", "{harbor}");
    assert_eq!(harbor["live_revision"], 1, "{harbor}");

    // The site serves it: its image byte for byte, and its templates render the site.
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh("harbor")
        .await
        .expect("serve the imported theme");
    let (version, _) = site
        .state
        .theme
        .asset("harbor", "img/logo.png")
        .expect("its image is served");
    let (status, headers, body) = download(
        &site.state,
        "",
        &format!("/_fp/theme/harbor/{version}/img/logo.png"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(body, PNG);
    site.state.theme.swap_to("harbor");
    assert_eq!(site.state.theme.rendered_id(), "harbor");

    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::COOKIE, site.cookie.parse().unwrap());
    let admin = session::authenticate(&headers, &site.state).await.unwrap();
    let page = service::preview_theme(&site.state, &admin, "harbor", "/", Some("live"))
        .await
        .expect("render the home page with it");
    assert_eq!(page.status, 200);
    assert!(page.html.unwrap().contains(MARKER));
}

#[tokio::test]
async fn a_hostile_broken_or_clashing_archive_is_refused_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let before = theme_ids(&site.state, &site.cookie).await;
    let escaping = pack([("../theme.toml", &b"id = \"x\""[..])], None, "").unwrap();
    let broken = zip_of(
        &example_as("broken", |path, text| match path {
            "home.html" => "{% if %}".to_owned(),
            _ => text,
        }),
        None,
    );
    for (case, archive, field) in [
        (
            "not a zip",
            b"definitely not a zip".to_vec(),
            Some("archive"),
        ),
        ("empty", Vec::new(), Some("archive")),
        ("escaping path", escaping, Some("archive")),
        ("a taken id", theme_zip(THEME, None), Some("theme.toml")),
        ("a broken template", broken, None),
    ] {
        let (status, body) = import_as(&site.state, &site.cookie, "", archive).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: {body}");
        if let Some(field) = field {
            assert_eq!(body["field"], field, "{case}: {body}");
        }
        assert!(
            body["error"].as_str().is_some_and(|m| !m.is_empty()),
            "{case}: {body}"
        );
        if case != "a taken id" {
            assert!(
                body["problems"].as_array().is_some_and(|p| !p.is_empty()),
                "{case} names its problems: {body}"
            );
        }
    }
    assert_eq!(theme_ids(&site.state, &site.cookie).await, before);
}

#[tokio::test]
async fn a_whole_theme_zip_reimports_elsewhere_to_the_same_tree_with_its_image() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let (status, written) = site
        .call(
            "PUT",
            &format!("{t}/draft"),
            Some(json!({"draft_version": 0, "files": [
                {"path": "assets/img/logo.png", "content_base64": STANDARD.encode(PNG)},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    let (status, published) = site.publish(1, "Add a logo").await;
    assert_eq!(status, StatusCode::OK, "{published}");
    let live_tree = published["tree_hash"].as_str().unwrap().to_owned();

    let (status, headers, archive) = download(
        &site.state,
        &site.cookie,
        &format!("{t}/export?format=zip&scope=theme"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/zip");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"minimal-live-r2.zip\""
    );
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");

    // Another site, with no theme folders, imports it as the very same tree.
    let other_dir = tempfile::tempdir().unwrap();
    let (other_store, other) = boot(other_dir.path());
    let other_cookie = admin_cookie(&other, &other_store).await;
    let (status, imported) = import_as(&other, &other_cookie, "", archive).await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(imported["id"], THEME);
    assert_eq!(imported["folder"], THEME);
    assert_eq!(imported["revision"]["tree_hash"], live_tree.as_str());
    let (status, logo) = send(
        &other,
        "GET",
        &format!("{t}/files/assets/img/logo.png"),
        &other_cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{logo}");
    assert_eq!(logo["encoding"], "base64");
    assert_eq!(
        STANDARD.decode(logo["content"].as_str().unwrap()).unwrap(),
        PNG
    );

    // The changes zip holds just the changed file: not a theme folder, so not importable.
    let (status, headers, changes) =
        download(&site.state, &site.cookie, &format!("{t}/export?format=zip")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"minimal-live-r2-changes.zip\""
    );
    let (status, body) = import_as(&other, &other_cookie, "", changes).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "archive", "{body}");
}

#[tokio::test]
async fn an_editor_may_neither_import_nor_export_a_zip() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let before = theme_ids(&site.state, &site.cookie).await;
    seed_user(&site.store, "eddie", "hunter2hunter2", "editor").await;
    let editor = login_cookie(&site.state, "eddie").await;

    let (status, body) = import_as(&site.state, &editor, "", theme_zip("harbor", None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // Refused from the request's head, before its body is read: past the body limit, an
    // Editor still gets 403, never the 413 that reading the body would answer.
    let oversized = vec![0u8; crate::admin::themes::routes::MAX_IMPORT_ARCHIVE_BYTES + 1];
    let (status, body) = import_as(&site.state, &editor, "", oversized).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _, _) = download(
        &site.state,
        &editor,
        &format!("/admin/api/themes/{THEME}/export?format=zip&scope=theme"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(theme_ids(&site.state, &site.cookie).await, before);
}

#[test]
fn the_import_limit_is_the_one_the_admin_checks_before_uploading() {
    // The admin SPA refuses a larger file before uploading it, with its own copy of this
    // number (`ferropress-admin`'s `api::themes::MAX_IMPORT_ARCHIVE_BYTES`): change both.
    assert_eq!(
        crate::admin::themes::routes::MAX_IMPORT_ARCHIVE_BYTES,
        (64 + 6 + 2) << 20
    );
}
