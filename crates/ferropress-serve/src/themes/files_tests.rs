//! Themes loaded from an in-memory file map ([`ThemeFiles`]): a tree built purely in memory
//! renders and serves its assets, a folder and the same bytes in memory load identically, and
//! bad trees are refused with an error that says why.

use std::collections::BTreeMap;
use std::path::Path;

use super::files::ThemeFiles;
use super::samples::{not_found_sample_context, sample_context};
use super::*;

/// A complete theme tree with id `id`: a manifest with a menu and a widget area, the four
/// templates plus `404.html`, a stylesheet linked through `asset_url`, and a binary image.
fn tree(id: &str) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut put = |path: &str, bytes: &[u8]| {
        files.insert(path.to_owned(), bytes.to_vec());
    };
    put(
        "theme.toml",
        format!("id = \"{id}\"\nname = \"In memory\"\n[widget_areas]\nsidebar = \"Side\"\n")
            .as_bytes(),
    );
    put(
        "base.html",
        b"<!doctype html><html><head><link rel=\"stylesheet\" href=\"{{ asset_url('css/site.css') }}\">\
          </head><body><img src=\"{{ asset_url('img/dot.png') }}\">{% block main %}{% endblock %}</body></html>",
    );
    put(
        "single.html",
        b"{% extends \"base.html\" %}{% block main %}<h1>{{ title }}</h1>{% endblock %}",
    );
    put(
        "home.html",
        b"{% extends \"base.html\" %}{% block main %}{% for p in posts %}<a href=\"{{ p.url }}\">{{ p.title }}</a>{% endfor %}{% endblock %}",
    );
    put(
        "page-wide.html",
        b"{% extends \"base.html\" %}{% block main %}<article>{{ body | safe }}</article>{% endblock %}",
    );
    put(
        "404.html",
        b"{% extends \"base.html\" %}{% block main %}<p>No {{ path }}</p>{% endblock %}",
    );
    put("assets/css/site.css", b"body{color:teal}");
    // Not UTF-8: assets are bytes, only text files must decode.
    put("assets/img/dot.png", &[0x89, b'P', b'N', b'G', 0xff, 0x00]);
    files
}

/// Register `files` on top of the built-in theme.
fn registry_with(files: BTreeMap<String, Vec<u8>>) -> Result<(ThemeRegistry, String), String> {
    let mut registry = ThemeRegistry::builtin();
    let id = registry.insert_files(ThemeFiles::new(files)?)?;
    Ok((registry, id))
}

/// The error loading `files` gives, whichever step refuses it.
fn refusal(files: BTreeMap<String, Vec<u8>>) -> String {
    registry_with(files).err().expect("the tree is refused")
}

#[test]
fn a_theme_built_in_memory_renders_and_serves_its_assets() {
    let (registry, id) = registry_with(tree("mem")).expect("the tree loads");
    assert_eq!(id, "mem");
    assert!(
        registry
            .choices()
            .iter()
            .any(|c| c.value == "mem" && c.label == "In memory"),
        "it is selectable like a folder theme"
    );
    assert_eq!(
        registry.widget_areas("mem"),
        [("sidebar".to_owned(), "Side".to_owned())]
    );

    let (version, css) = registry.asset("mem", "css/site.css").expect("css served");
    assert_eq!(&css.bytes[..], b"body{color:teal}");
    assert_eq!(css.content_type, "text/css; charset=utf-8");
    let (_, png) = registry.asset("mem", "img/dot.png").expect("png served");
    assert_eq!(png.content_type, "image/png");
    assert_eq!(&png.bytes[..], [0x89, b'P', b'N', b'G', 0xff, 0x00]);
    assert!(registry.asset("mem", "theme.toml").is_none());

    let engine = registry.build("mem").expect("builds");
    let home = engine
        .render(
            "home.html",
            &sample_context(true, serde_json::json!([{"title": "Hi", "url": "/hi"}])),
        )
        .expect("home renders");
    assert!(
        home.contains(&format!("href=\"/_fp/theme/mem/{version}/css/site.css\"")),
        "{home}"
    );
    assert!(home.contains(&format!("src=\"/_fp/theme/mem/{version}/img/dot.png\"")));
    assert!(home.contains(">Hi</a>"), "{home}");
    let not_found = engine
        .render("404.html", &not_found_sample_context())
        .expect("404 renders");
    assert!(
        not_found.contains("<p>No &#x2f;no-such-page</p>"),
        "{not_found}"
    );
}

/// Read every file under `dir` into a tree with plain `std::fs` (no theme code), so the
/// folder and in-memory paths are compared against an independent reading of the bytes.
fn read_tree(dir: &Path, prefix: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let rel = format!("{prefix}{name}");
        if entry.file_type().unwrap().is_dir() {
            read_tree(&entry.path(), &format!("{rel}/"), out);
        } else {
            out.insert(rel, std::fs::read(entry.path()).unwrap());
        }
    }
}

/// Everything a registry exposes about theme `id`: every production render, every asset with
/// its version, type and ETag, and the manifest data.
fn fingerprint(registry: &ThemeRegistry, id: &str) -> Vec<String> {
    let engine = registry.build(id).expect("builds");
    let posts = serde_json::json!([{"title": "T", "url": "/t", "excerpt": "e"}]);
    let mut out = Vec::new();
    for (template, ctx) in [
        ("single.html", sample_context(false, serde_json::json!([]))),
        (
            "page-wide.html",
            sample_context(false, serde_json::json!([])),
        ),
        ("home.html", sample_context(true, posts)),
        ("home.html", sample_context(true, serde_json::json!([]))),
        ("404.html", not_found_sample_context()),
    ] {
        out.push(engine.render(template, &ctx).expect("renders"));
    }
    for path in registry.asset_paths(id) {
        let (version, asset) = registry.asset(id, &path).unwrap();
        out.push(format!(
            "{path} {version} {} {} {:?}",
            asset.content_type, asset.etag, asset.bytes
        ));
    }
    out.push(format!(
        "{:?} {:?} {:?}",
        registry.locations(id),
        registry.widget_areas(id),
        registry.settings(id).map(ThemeSettings::defaults)
    ));
    out
}

#[test]
fn a_folder_theme_and_the_same_tree_in_memory_load_identically() {
    let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes");
    let from_folder = ThemeRegistry::load_dir(&themes);
    assert!(
        from_folder.asset_paths("minimal").len() >= 2,
        "the example theme ships assets, so their versions are compared too"
    );

    let mut files = BTreeMap::new();
    read_tree(&themes.join("minimal"), "", &mut files);
    let (from_memory, id) = registry_with(files.clone()).expect("the same bytes load");
    assert_eq!(id, "minimal");
    assert_eq!(
        fingerprint(&from_folder, "minimal"),
        fingerprint(&from_memory, "minimal")
    );

    // Reading the folder yields exactly the bytes on disk, and nothing else.
    let read = ThemeFiles::read_dir(&themes.join("minimal")).expect("reads");
    assert_eq!(read, ThemeFiles::new(files).unwrap());
}

#[test]
fn reading_a_folder_takes_only_the_theme_tree() {
    let tmp = tempfile::tempdir().unwrap();
    super::tests::write_theme(tmp.path(), "t", "m");
    let dir = tmp.path().join("t");
    std::fs::write(dir.join("README.md"), "docs").unwrap();
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".git/config"), "x").unwrap();
    std::fs::create_dir_all(dir.join("assets/css")).unwrap();
    std::fs::write(dir.join("assets/css/a.css"), "a{}").unwrap();
    std::fs::write(dir.join("assets/.env"), "SECRET=1").unwrap();

    let read = ThemeFiles::read_dir(&dir).expect("reads");
    assert_eq!(
        read.paths().collect::<Vec<_>>(),
        [
            "assets/css/a.css",
            "base.html",
            "home.html",
            "page-wide.html",
            "single.html",
            "theme.toml"
        ]
    );
}

#[test]
fn a_tree_without_theme_toml_is_refused() {
    let mut files = tree("mem");
    files.remove("theme.toml");
    let err = refusal(files);
    assert_eq!(err, "the theme has no theme.toml");
}

#[test]
fn a_tree_missing_a_template_is_refused() {
    let mut files = tree("mem");
    files.remove("single.html");
    assert_eq!(refusal(files), "the theme has no single.html");
}

#[test]
fn paths_escaping_the_root_are_refused() {
    for path in [
        "../evil.html",
        "assets/../theme.toml",
        "assets/css/../../base.html",
        "/etc/passwd",
        "assets\\..\\x.css",
        "..",
    ] {
        let mut files = tree("mem");
        files.insert(path.to_owned(), b"x".to_vec());
        let err = refusal(files);
        assert!(
            err.contains(&format!("{path:?}")) && err.contains("escapes the theme root"),
            "{path}: {err}"
        );
    }
}

#[test]
fn paths_outside_a_theme_tree_are_refused() {
    for (path, expect) in [
        ("README.md", "is not part of a theme tree"),
        ("partials/nav.html", "is not part of a theme tree"),
        ("assets", "is not part of a theme tree"),
        ("assets/.env", "invalid asset path"),
        ("assets/css//a.css", "invalid asset path"),
        ("assets/", "invalid asset path"),
        ("", "is not part of a theme tree"),
    ] {
        let mut files = tree("mem");
        files.insert(path.to_owned(), b"x".to_vec());
        let err = refusal(files);
        assert!(err.contains(expect), "{path:?}: {err}");
    }
}

#[test]
fn a_non_utf8_template_is_refused() {
    for name in ["base.html", "404.html", "theme.toml"] {
        let mut files = tree("mem");
        files.insert(name.to_owned(), vec![b'<', 0xff, 0xfe, b'>']);
        let err = refusal(files);
        assert!(
            err.starts_with(&format!("{name} is not valid UTF-8")),
            "{name}: {err}"
        );
    }
}

#[test]
fn a_non_utf8_template_in_a_folder_is_skipped() {
    let tmp = tempfile::tempdir().unwrap();
    super::tests::write_theme(tmp.path(), "t", "m");
    std::fs::write(tmp.path().join("t/home.html"), [0xffu8, 0xfe]).unwrap();
    let err = ThemeFiles::read_dir(&tmp.path().join("t"))
        .and_then(super::load::load_theme)
        .err()
        .expect("refused");
    assert!(err.starts_with("home.html is not valid UTF-8"), "{err}");
    let registry = ThemeRegistry::load_dir(tmp.path());
    assert!(!registry.choices().iter().any(|c| c.value == "t"));
}

#[test]
fn a_tree_that_fails_the_loader_is_refused_like_a_folder() {
    let mut files = tree("mem");
    files.insert(
        "base.html".to_owned(),
        b"<link href=\"{{ asset_url('css/missing.css') }}\">{% block main %}{% endblock %}"
            .to_vec(),
    );
    let err = refusal(files);
    assert!(err.contains("css/missing.css"), "{err}");
}

#[test]
fn an_in_memory_tree_cannot_shadow_a_registered_theme() {
    let mut registry = ThemeRegistry::builtin();
    let builtin = registry.build(DEFAULT_THEME).unwrap();
    let before = builtin
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .unwrap();

    let err = registry
        .insert_files(ThemeFiles::new(tree(DEFAULT_THEME)).unwrap())
        .expect_err("the built-in id is taken");
    assert!(err.contains("already registered"), "{err}");
    let after = registry
        .build(DEFAULT_THEME)
        .unwrap()
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .unwrap();
    assert_eq!(before, after, "the built-in is untouched");

    registry
        .insert_files(ThemeFiles::new(tree("mem")).unwrap())
        .expect("first wins");
    let err = registry
        .insert_files(ThemeFiles::new(tree("mem")).unwrap())
        .expect_err("a second tree with the same id is refused");
    assert!(err.contains("\"mem\" is already registered"), "{err}");
}
