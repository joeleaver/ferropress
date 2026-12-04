//! External-theme contract: every theme folder under check LOADS. The registry skips (and
//! only logs) a theme that fails to load, so without this a broken theme would leave the
//! other contract checks passing on the themes that did load. The load-time rules include
//! the theme-options one: a template that reads `theme_settings.X` for an option its
//! `theme.toml` does not declare under `[settings]` is refused.

use std::path::{Path, PathBuf};

use super::external_theme::example_themes_dir;

/// The themes dirs under check: the bundled example always, plus
/// `FERROPRESS_EXTERNAL_THEME_DIR` when set (as in the other contract checks).
fn themes_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![example_themes_dir()];
    if let Ok(dir) = std::env::var("FERROPRESS_EXTERNAL_THEME_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    dirs
}

/// Every theme folder (a subfolder with a `theme.toml`) under `dir` that fails to load, as
/// `(folder, error)`, in folder order.
fn load_failures(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("reading themes dir {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("theme.toml").is_file())
        .collect();
    folders.sort();
    folders
        .into_iter()
        .filter_map(|folder| {
            crate::themes::check_theme_folder(&folder)
                .err()
                .map(|e| (folder, e))
        })
        .collect()
}

#[test]
fn external_theme_every_theme_folder_loads() {
    for dir in themes_dirs() {
        let failures = load_failures(&dir);
        assert!(
            failures.is_empty(),
            "themes under {} fail to load (the site would skip them):\n{}",
            dir.display(),
            failures
                .iter()
                .map(|(folder, e)| format!("  {}: {e}", folder.display()))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

/// The probe can fail: a theme reading an option it does not declare is reported, with the
/// option named.
#[test]
fn an_undeclared_theme_option_fails_the_load_check() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let d = tmp.path().join("probe");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("theme.toml"),
        "id = \"probe\"\n\n[settings.declared]\ntype = \"boolean\"\nlabel = \"Declared\"\n\
         default = true\n",
    )
    .unwrap();
    std::fs::write(
        d.join("base.html"),
        "<!doctype html><title>{{ page_title }}</title>{% block main %}{% endblock %}",
    )
    .unwrap();
    for (name, body) in [
        ("single.html", "{{ body | safe }}"),
        (
            "home.html",
            "{% if theme_settings.declared %}{{ theme_settings.missing }}{% endif %}",
        ),
        ("page-wide.html", "{{ body | safe }}"),
    ] {
        std::fs::write(
            d.join(name),
            format!("{{% extends \"base.html\" %}}{{% block main %}}{body}{{% endblock %}}"),
        )
        .unwrap();
    }

    let failures = load_failures(tmp.path());
    assert_eq!(failures.len(), 1, "{failures:?}");
    let error = &failures[0].1;
    assert!(
        error.contains("theme_settings.missing") && !error.contains("theme_settings.declared"),
        "the error names only the undeclared option: {error}"
    );
}
