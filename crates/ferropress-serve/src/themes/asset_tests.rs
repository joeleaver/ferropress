//! Theme static assets: what the loader admits and refuses, the version hash, and the
//! `asset_url` template function across a live theme switch.

use std::collections::BTreeMap;
use std::path::Path;

use super::assets::{
    MAX_ASSET_BYTES, THEME_ASSET_URL_PREFIX, ThemeAssets, asset_url, valid_asset_path,
};
use super::samples::sample_context;
use super::tests::write_theme;
use super::*;

/// The asset set the loader builds from folder `theme`: its `assets/` walk, through
/// [`ThemeAssets::from_files`].
fn load_dir(theme: &Path) -> Result<ThemeAssets, String> {
    ThemeAssets::from_files(super::assets::read_assets_dir(theme)?)
}

/// Write `bytes` to `<theme>/assets/<rel>`, creating parent dirs.
fn write_asset(theme: &Path, rel: &str, bytes: &[u8]) {
    let path = theme.join("assets").join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Rewrite `<theme>/base.html` to link `css/site.css` through `asset_url`, tagged `marker`.
fn link_stylesheet(theme: &Path, marker: &str) {
    std::fs::write(
        theme.join("base.html"),
        format!(
            "<!doctype html><html><head><link rel=\"stylesheet\" href=\"{{{{ asset_url('css/site.css') }}}}\">\
             <!--{marker}--></head><body>{{% block main %}}{{% endblock %}}</body></html>"
        ),
    )
    .unwrap();
}

fn render_home(engine: &ThemeEngine) -> String {
    engine
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .expect("home renders")
}

#[test]
fn the_loader_admits_visible_files_recursively_with_types_and_etags() {
    let tmp = tempfile::tempdir().unwrap();
    let theme = tmp.path().join("t");
    write_asset(&theme, "css/site.css", b"body{}");
    write_asset(&theme, "img/logo.svg", b"<svg/>");
    write_asset(&theme, "fonts/sans.woff2", b"wOF2");
    write_asset(&theme, "js/app.js", b"1");
    write_asset(&theme, ".DS_Store", b"x");
    write_asset(&theme, "css/.site.css.swp", b"x");
    write_asset(&theme, ".git/config", b"x");

    let assets = load_dir(&theme).expect("assets load");
    let paths: Vec<&str> = assets.paths().collect();
    assert_eq!(
        paths,
        [
            "css/site.css",
            "fonts/sans.woff2",
            "img/logo.svg",
            "js/app.js"
        ],
        "hidden files and folders are never admitted"
    );
    let css = assets.get("css/site.css").unwrap();
    assert_eq!(css.content_type, "text/css; charset=utf-8");
    assert_eq!(&css.bytes[..], b"body{}");
    assert!(
        css.etag.starts_with('"') && css.etag.ends_with('"'),
        "{}",
        css.etag
    );
    assert_eq!(
        assets.get("img/logo.svg").unwrap().content_type,
        "image/svg+xml; charset=utf-8"
    );
    assert_eq!(
        assets.get("fonts/sans.woff2").unwrap().content_type,
        "font/woff2"
    );
    assert!(
        assets
            .get("js/app.js")
            .unwrap()
            .content_type
            .contains("javascript")
    );
}

#[test]
fn a_theme_without_an_assets_folder_has_none() {
    let tmp = tempfile::tempdir().unwrap();
    let assets = load_dir(tmp.path()).expect("loads");
    assert_eq!(assets.paths().count(), 0);
}

#[cfg(unix)]
#[test]
fn symlinks_are_followed_only_inside_assets() {
    let tmp = tempfile::tempdir().unwrap();
    let theme = tmp.path().join("t");
    write_asset(&theme, "css/site.css", b"body{}");
    std::fs::write(tmp.path().join("secret.txt"), b"outside").unwrap();
    std::fs::write(theme.join("theme.toml"), b"id = \"t\"").unwrap();
    let assets_dir = theme.join("assets");
    std::os::unix::fs::symlink(tmp.path().join("secret.txt"), assets_dir.join("escape.txt"))
        .unwrap();
    std::os::unix::fs::symlink(tmp.path(), assets_dir.join("escape-dir")).unwrap();
    std::os::unix::fs::symlink("../theme.toml", assets_dir.join("manifest.toml")).unwrap();
    std::os::unix::fs::symlink("css", assets_dir.join("styles")).unwrap();
    std::os::unix::fs::symlink("nowhere", assets_dir.join("dangling.css")).unwrap();
    std::os::unix::fs::symlink("..", assets_dir.join("css/loop")).unwrap();
    // Inside the theme but outside `assets/`: the whole theme folder.
    std::os::unix::fs::symlink("..", assets_dir.join("all")).unwrap();
    // A visible name for a hidden file.
    std::fs::write(assets_dir.join(".secret"), b"hidden").unwrap();
    std::os::unix::fs::symlink(".secret", assets_dir.join("peek.txt")).unwrap();

    let assets = load_dir(&theme).expect("assets load");
    let paths: Vec<&str> = assets.paths().collect();
    assert_eq!(
        paths,
        ["css/site.css", "styles/site.css"],
        "symlinks to visible files inside assets/ are followed; ones that escape the theme, \
         reach its manifest or templates, name a hidden file, dangle or loop are refused"
    );
}

#[cfg(unix)]
#[test]
fn an_assets_folder_that_is_a_symlink_serves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("site.css"), b"body{}").unwrap();
    // Outside the theme, the theme itself, and another folder of the theme.
    for target in [elsewhere.clone(), ".".into(), "parts".into()] {
        let theme = tempfile::tempdir().unwrap();
        std::fs::write(theme.path().join("theme.toml"), b"id = \"t\"").unwrap();
        std::fs::create_dir_all(theme.path().join("parts")).unwrap();
        std::fs::write(theme.path().join("parts/header.html"), b"<h1>").unwrap();
        std::os::unix::fs::symlink(&target, theme.path().join("assets")).unwrap();

        let assets = load_dir(theme.path()).expect("loads");
        assert_eq!(assets.paths().count(), 0, "assets -> {}", target.display());
    }
}

#[test]
fn the_version_changes_with_content_and_names_and_nothing_else() {
    let files = |pairs: &[(&str, &[u8])]| {
        pairs
            .iter()
            .map(|(p, b)| ((*p).to_owned(), b.to_vec()))
            .collect::<BTreeMap<_, _>>()
    };
    let v = |pairs: &[(&str, &[u8])]| {
        ThemeAssets::from_files(files(pairs))
            .unwrap()
            .version()
            .to_owned()
    };
    let base = v(&[("css/a.css", b"a"), ("img/b.png", b"b")]);
    assert_eq!(base, v(&[("css/a.css", b"a"), ("img/b.png", b"b")]));
    assert_ne!(base, v(&[("css/a.css", b"A"), ("img/b.png", b"b")]));
    assert_ne!(base, v(&[("css/z.css", b"a"), ("img/b.png", b"b")]));
    assert_ne!(base, v(&[("css/a.css", b"a")]));
    // The length prefix keeps a split between name and bytes from colliding.
    assert_ne!(v(&[("ab", b"c")]), v(&[("a", b"bc")]));
}

#[test]
fn caps_and_invalid_paths_refuse_the_whole_set() {
    let one = |path: &str, bytes: Vec<u8>| {
        ThemeAssets::from_files(BTreeMap::from([(path.to_owned(), bytes)]))
    };
    let too_big = vec![0u8; MAX_ASSET_BYTES as usize + 1];
    assert!(one("big.bin", too_big).unwrap_err().contains("big.bin"));
    for bad in [
        "",
        "../x",
        "a/../b",
        ".env",
        "a//b",
        "/abs",
        "a\\b",
        "x/.hidden/y",
    ] {
        assert!(one(bad, b"x".to_vec()).is_err(), "{bad:?}");
        assert!(!valid_asset_path(bad), "{bad:?}");
    }
    assert!(valid_asset_path("css/site.min.css"));
}

#[test]
fn asset_urls_carry_the_theme_the_version_and_encoded_segments() {
    assert_eq!(
        asset_url("aurora", "0123abcd", "fonts/my font.woff2"),
        format!("{THEME_ASSET_URL_PREFIX}aurora/0123abcd/fonts/my%20font.woff2")
    );
    // Safe to emit unescaped: no HTML-special character survives.
    let url = asset_url("aurora", "0123abcd", "a&b/<c>/\"d'.css");
    assert!(!url.contains(['&', '<', '>', '"', '\'']), "{url}");
}

#[test]
fn asset_url_in_a_template_yields_the_hashed_url_of_the_theme() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA");
    let theme = tmp.path().join("aurora");
    write_asset(&theme, "css/site.css", b"body{color:red}");
    link_stylesheet(&theme, "AURORA");

    let registry = ThemeRegistry::load_dir(tmp.path());
    let (version, asset) = registry.asset("aurora", "css/site.css").expect("served");
    assert_eq!(&asset.bytes[..], b"body{color:red}");
    let html = render_home(&registry.build("aurora").unwrap());
    assert!(
        html.contains(&format!(
            "href=\"/_fp/theme/aurora/{version}/css/site.css\""
        )),
        "{html}"
    );
    // Assets never fall back to the default theme, and only shipped paths answer.
    assert!(registry.asset("ghost", "css/site.css").is_none());
    assert!(registry.asset("aurora", "css/other.css").is_none());
    assert!(registry.asset("aurora", "../theme.toml").is_none());
}

#[test]
fn a_template_referencing_a_missing_asset_rejects_the_theme_at_load() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA");
    link_stylesheet(&tmp.path().join("aurora"), "AURORA");
    let registry = ThemeRegistry::load_dir(tmp.path());
    assert!(
        !registry.choices().iter().any(|c| c.value == "aurora"),
        "registered ⇒ renderable: an unresolvable asset_url keeps the theme out"
    );
}

#[test]
fn switching_theme_switches_asset_urls_without_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    for id in ["aurora", "borealis"] {
        write_theme(tmp.path(), id, id);
        let theme = tmp.path().join(id);
        write_asset(&theme, "css/site.css", id.as_bytes());
        link_stylesheet(&theme, id);
    }
    let registry = ThemeRegistry::load_dir(tmp.path());
    let url = |id: &str| {
        let (version, _) = registry.asset(id, "css/site.css").unwrap();
        format!("/_fp/theme/{id}/{version}/css/site.css")
    };
    let (aurora, borealis) = (url("aurora"), url("borealis"));
    let handle = ThemeHandle::new(registry, "aurora").unwrap();

    assert!(render_home(&handle.current()).contains(&aurora));
    handle.swap_to("borealis");
    let html = render_home(&handle.current());
    assert!(html.contains(&borealis), "{html}");
    assert!(!html.contains(&aurora), "{html}");
    // The inactive theme's assets stay served (a page framed before the switch still loads).
    assert!(handle.asset("aurora", "css/site.css").is_some());
}

#[test]
fn the_builtin_theme_has_asset_url_but_ships_no_assets() {
    let engine = ThemeRegistry::builtin().build(DEFAULT_THEME).unwrap();
    assert!(
        render_home(&engine).contains("<html"),
        "the built-in still renders"
    );
    assert!(
        ThemeRegistry::builtin()
            .asset(DEFAULT_THEME, "x.css")
            .is_none()
    );
}
