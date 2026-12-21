//! Unit tests for the theme registry, disk loading and the live handle.

use super::samples::{archive_and_is_home_pairing_is_valid, sample_context};
use super::*;
use crate::{AuthorDirectory, Chrome, WidgetBoard};
use std::sync::Arc;

/// Write a minimal valid on-disk theme (manifest + the four canonical templates) into
/// `parent/<id>/`, whose base carries `marker` so a render can be attributed to it.
pub(super) fn write_theme(parent: &Path, id: &str, marker: &str) {
    let dir = parent.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("theme.toml"),
        format!("id = \"{id}\"\nname = \"{id} theme\"\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("base.html"),
        format!(
            "<!doctype html><html><head><title>{{{{ page_title }}}}</title><!--{marker}--></head>\
             <body>{{% block main %}}{{% endblock %}}</body></html>"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("single.html"),
        "{% extends \"base.html\" %}{% block main %}<h1>{{ title }}</h1>{{ body | safe }}{% endblock %}",
    )
    .unwrap();
    std::fs::write(
        dir.join("home.html"),
        "{% extends \"base.html\" %}{% block main %}{% for post in posts %}<a href=\"{{ post.url }}\">{{ post.title }}</a>{% endfor %}{% endblock %}",
    )
    .unwrap();
    std::fs::write(
        dir.join("page-wide.html"),
        "{% extends \"base.html\" %}{% block main %}<article>{{ body | safe }}</article>{% endblock %}",
    )
    .unwrap();
}

/// F10 (review finding C13): `archive_and_is_home_pairing_is_valid` rejects ONLY the one
/// combination production can never emit (`archive: Some` + `is_home: true`) — proving the
/// `debug_assert` in `load_theme`'s probe loop actually has teeth, independent of whatever
/// the current probe shapes happen to construct.
#[test]
fn archive_and_is_home_pairing_rejects_only_the_impossible_combination() {
    let archive_some = serde_json::json!({"name": "Fiction", "description": null, "total": 0});

    // The one illegal pairing.
    assert!(!archive_and_is_home_pairing_is_valid(&serde_json::json!({
        "archive": archive_some, "is_home": true
    })));

    // Every other combination is valid.
    assert!(archive_and_is_home_pairing_is_valid(&serde_json::json!({
        "archive": archive_some, "is_home": false
    })));
    assert!(archive_and_is_home_pairing_is_valid(
        &serde_json::json!({"archive": null, "is_home": true})
    ));
    assert!(archive_and_is_home_pairing_is_valid(
        &serde_json::json!({"archive": null, "is_home": false})
    ));
    // No "archive" key at all (the single/page-wide probe shapes) — treated as `None`.
    assert!(archive_and_is_home_pairing_is_valid(
        &serde_json::json!({"is_home": true})
    ));
}

#[test]
fn builtin_registry_always_has_the_default_and_it_builds() {
    let reg = ThemeRegistry::builtin();
    // The invariant the fallback + boot depend on: DEFAULT_THEME is always seeded.
    assert!(reg.build(DEFAULT_THEME).is_ok(), "the default theme builds");
    let choices = reg.choices();
    assert_eq!(
        choices.first().map(|c| c.value.as_str()),
        Some(DEFAULT_THEME)
    );
    assert_eq!(choices.len(), 1, "builtin registry offers only the default");
}

#[test]
fn builtin_nav_renders_apg_disclosure_and_no_aria_haspopup() {
    // The sample nav's "Guides" is a label-only PARENT (href:null, one child) — the exact WP
    // shape the a11y fix targets. In the PRIMARY (flyout) nav it must become a focusable
    // disclosure <button aria-expanded aria-controls>, and its child <ul> must carry that id.
    let engine = ThemeRegistry::builtin().build(DEFAULT_THEME).unwrap();
    let html = engine
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .expect("home renders");

    // aria-haspopup is semantically wrong for a CSS/JS flyout of links — it must appear NOWHERE.
    assert!(
        !html.contains("aria-haspopup"),
        "nav must not assert a role=menu widget via aria-haspopup"
    );
    // The label-only parent is a disclosure button controlling its submenu list.
    assert!(
        html.contains("class=\"navtree__label navsub-toggle\"")
            && html.contains("aria-expanded=\"false\"")
            && html.contains("aria-controls=\"nav-primary-2\""),
        "the label-only primary parent renders an APG disclosure button: {html}"
    );
    assert!(
        html.contains("<ul class=\"navtree\" id=\"nav-primary-2\">"),
        "the controlled submenu <ul> carries the aria-controls id: {html}"
    );
    // Progressive enhancement: the fp-js gate + the disclosure controller ship in the page.
    assert!(
        html.contains("html:not(.fp-js)") && html.contains("classList.add('fp-js')"),
        "the no-JS fallback gate + JS controller are present"
    );
    // The FOOTER nav (flyout=false) gets NO disclosure buttons — its submenus render inline.
    // Bound the slice to the footer <nav>…</nav> only: the CSS `.colophon-nav` rule (in <head>)
    // and the JS controller (`.navsub-toggle`, after the footer) both mention the class.
    let f_start = html
        .find("aria-label=\"Footer\"")
        .expect("footer nav present");
    let f_end = f_start + html[f_start..].find("</nav>").expect("footer nav closes");
    let footer = &html[f_start..f_end];
    assert!(
        !footer.contains("navsub-toggle"),
        "footer nav must not emit disclosure toggles"
    );
}

#[test]
fn load_dir_missing_is_builtin_only() {
    let reg = ThemeRegistry::load_dir(Path::new("/no/such/themes/dir"));
    assert_eq!(reg.choices().len(), 1);
    assert_eq!(reg.choices()[0].value, DEFAULT_THEME);
}

#[test]
fn load_dir_admits_a_valid_theme_and_orders_choices() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA-MARK");
    let reg = ThemeRegistry::load_dir(tmp.path());

    // Both present; default first, then the disk theme.
    let choices = reg.choices();
    assert_eq!(choices[0].value, DEFAULT_THEME);
    assert!(
        choices
            .iter()
            .any(|c| c.value == "aurora" && c.label == "aurora theme")
    );

    // The disk theme builds + renders with its own marker.
    let engine = reg.build("aurora").expect("aurora builds");
    let home = engine
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .expect("aurora home renders");
    assert!(
        home.contains("AURORA-MARK"),
        "the aurora base framed it: {home}"
    );
}

#[test]
fn a_broken_theme_is_skipped_not_admitted() {
    let tmp = tempfile::tempdir().unwrap();
    // Valid manifest + all four files, but base.html has a MiniJinja syntax error.
    let dir = tmp.path().join("broken");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("theme.toml"), "id = \"broken\"\n").unwrap();
    std::fs::write(
        dir.join("base.html"),
        "<html>{% block main %}{% endblock %}",
    )
    .unwrap();
    // Unterminated tag -> add_template (compile) fails.
    std::fs::write(
        dir.join("single.html"),
        "{% extends \"base.html\" %}{% block main %}{% if %}oops{% endblock %}",
    )
    .unwrap();
    std::fs::write(
        dir.join("home.html"),
        "{% extends \"base.html\" %}{% block main %}{% endblock %}",
    )
    .unwrap();
    std::fs::write(
        dir.join("page-wide.html"),
        "{% extends \"base.html\" %}{% block main %}{% endblock %}",
    )
    .unwrap();

    let reg = ThemeRegistry::load_dir(tmp.path());
    assert!(
        !reg.choices().iter().any(|c| c.value == "broken"),
        "a theme that fails to compile must NOT be registered",
    );
}

#[test]
fn a_disk_theme_cannot_shadow_the_builtin() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), DEFAULT_THEME, "IMPOSTER"); // claims "letterpress"
    let reg = ThemeRegistry::load_dir(tmp.path());
    // Still exactly the built-in, and it is the REAL built-in (no imposter marker).
    assert_eq!(reg.choices().len(), 1);
    let home = reg
        .build(DEFAULT_THEME)
        .unwrap()
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .unwrap();
    assert!(!home.contains("IMPOSTER"), "the built-in is un-shadowable");
}

#[test]
fn unknown_id_builds_the_default() {
    let reg = ThemeRegistry::builtin();
    let unknown = reg.build("does-not-exist").unwrap();
    let default = reg.build(DEFAULT_THEME).unwrap();
    assert_eq!(
        unknown
            .render("home.html", &sample_context(true, serde_json::json!([])))
            .unwrap(),
        default
            .render("home.html", &sample_context(true, serde_json::json!([])))
            .unwrap(),
        "an unknown id renders exactly the default theme",
    );
}

#[test]
fn swap_to_rebuilds_only_on_a_real_change() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA-MARK");
    let handle = ThemeHandle::new(ThemeRegistry::load_dir(tmp.path()), DEFAULT_THEME)
        .expect("handle builds");

    // Unchanged id: no rebuild (the engine Arc is pointer-identical).
    let before = handle.current();
    handle.swap_to(DEFAULT_THEME);
    assert!(Arc::ptr_eq(&before, &handle.current()));
    assert_eq!(handle.current_id(), DEFAULT_THEME);

    // Real change: swaps to the disk theme.
    handle.swap_to("aurora");
    assert_eq!(handle.current_id(), "aurora");
    let home = handle
        .current()
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .unwrap();
    assert!(home.contains("AURORA-MARK"));

    // Build "error" path is exercised by an unknown id: build() resolves it to the default
    // engine, and the REQUESTED id is stored verbatim (self-healing).
    handle.swap_to("ghost");
    assert_eq!(handle.current_id(), "ghost");
    let home = handle
        .current()
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .unwrap();
    assert!(
        !home.contains("AURORA-MARK"),
        "unknown id renders the default, not aurora"
    );
}

#[test]
fn choices_appends_an_unavailable_current_theme() {
    // Active theme id that the registry does not know (its folder was removed).
    let handle = ThemeHandle::new(ThemeRegistry::builtin(), "vanished").expect("handle builds");
    let choices = handle.choices();
    let current = choices.iter().find(|c| c.value == "vanished");
    assert!(
        current.is_some(),
        "the current id is always offered so a PUT can't be rejected"
    );
    assert!(current.unwrap().label.contains("unavailable"));
}

/// Render the not-found page for `path` with `engine` and empty live snapshots.
async fn not_found_with(engine: &ThemeEngine, path: &str) -> String {
    crate::render_not_found(
        engine,
        &Chrome {
            now: 0,
            settings: &ferropress_render_form::SiteSettings::default(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
}

#[tokio::test]
async fn the_builtin_theme_ships_a_not_found_template() {
    let engine = ThemeRegistry::builtin().build(DEFAULT_THEME).unwrap();
    assert!(engine.has_template(crate::templates::NOT_FOUND_TEMPLATE));
    let html = not_found_with(&engine, "/gone").await;
    assert!(html.contains("class=\"nameplate\""), "{html}");
    assert!(html.contains("<code>&#x2f;gone</code>"), "{html}");
}

#[tokio::test]
async fn a_disk_themes_404_template_frames_the_not_found_page() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "own404", "OWN404-BASE");
    std::fs::write(
        tmp.path().join("own404").join("404.html"),
        "{% extends \"base.html\" %}{% block main %}<p>OWN404 {{ title }} at {{ path }}</p>{% endblock %}",
    )
    .unwrap();
    let reg = ThemeRegistry::load_dir(tmp.path());
    let engine = reg.build("own404").unwrap();
    let html = not_found_with(&engine, "/missing").await;
    assert!(
        html.contains("OWN404-BASE") && html.contains("OWN404 Page not found at &#x2f;missing"),
        "the theme's own 404.html (in its own chrome) renders the miss; got {html}"
    );
}

#[tokio::test]
async fn a_disk_theme_without_404_gets_the_core_fallback_page() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "no404", "NO404-BASE");
    let reg = ThemeRegistry::load_dir(tmp.path());
    assert!(
        reg.choices().iter().any(|c| c.value == "no404"),
        "404.html is optional: a theme without one still loads"
    );
    let engine = reg.build("no404").unwrap();
    assert!(!engine.has_template(crate::templates::NOT_FOUND_TEMPLATE));
    let html = not_found_with(&engine, "/missing").await;
    assert!(html.starts_with("<!doctype html>"), "{html}");
    assert!(html.contains("<h1>Page not found</h1>"), "{html}");
    assert!(
        !html.contains("NO404-BASE"),
        "the fallback is core's own document, not a half-framed theme page: {html}"
    );
}

#[test]
fn a_disk_theme_whose_404_fails_to_render_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "bad404", "BAD404-BASE");
    // Compiles, but fails at render time (an include of a template the theme never ships).
    std::fs::write(
        tmp.path().join("bad404").join("404.html"),
        "{% extends \"base.html\" %}{% block main %}{% include \"nope.html\" %}{% endblock %}",
    )
    .unwrap();
    let reg = ThemeRegistry::load_dir(tmp.path());
    assert!(
        !reg.choices().iter().any(|c| c.value == "bad404"),
        "a shipped 404.html is held to registered ⇒ renderable"
    );
}

/// Append `extra` TOML to a written theme's manifest.
fn append_manifest(parent: &Path, id: &str, extra: &str) {
    let path = parent.join(id).join("theme.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(extra);
    std::fs::write(path, text).unwrap();
}

fn areas(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, l)| ((*k).to_owned(), (*l).to_owned()))
        .collect()
}

#[test]
fn widget_areas_come_from_the_manifest_and_follow_the_live_theme() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA-MARK");
    append_manifest(
        tmp.path(),
        "aurora",
        "[widget_areas]\nrail = \"Right Rail\"\nbelow-post = \"  \"\n",
    );
    write_theme(tmp.path(), "bare", "BARE-MARK");
    let reg = ThemeRegistry::load_dir(tmp.path());

    assert_eq!(
        reg.widget_areas(DEFAULT_THEME),
        areas(&[("footer", "Footer"), ("sidebar", "Sidebar")]),
        "the built-in theme declares a sidebar and a footer"
    );
    assert_eq!(
        reg.widget_areas("aurora"),
        areas(&[("below-post", "below-post"), ("rail", "Right Rail")]),
        "key order; a blank label falls back to the key"
    );
    assert!(reg.widget_areas("bare").is_empty(), "no table, no areas");

    let handle = ThemeHandle::new(reg, DEFAULT_THEME).expect("handle builds");
    assert_eq!(handle.widget_areas().len(), 2);
    handle.swap_to("aurora");
    assert_eq!(
        handle.widget_areas(),
        areas(&[("below-post", "below-post"), ("rail", "Right Rail")])
    );
    handle.swap_to("bare");
    assert!(handle.widget_areas().is_empty());
}

#[test]
fn a_theme_with_a_bad_widget_area_key_is_rejected() {
    for bad in [
        "_system = \"Reserved\"",
        "\"two words\" = \"Spaced\"",
        "\"a.b\" = \"Dotted\"",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        write_theme(tmp.path(), "aurora", "AURORA-MARK");
        append_manifest(tmp.path(), "aurora", &format!("[widget_areas]\n{bad}\n"));
        let reg = ThemeRegistry::load_dir(tmp.path());
        assert!(
            !reg.choices().iter().any(|c| c.value == "aurora"),
            "{bad}: a theme declaring an unplaceable area is not admitted"
        );
    }
}
