use super::*;

#[derive(Serialize)]
struct Ctx {
    x: &'static str,
}

/// MF19 regression: autoescape must apply to EVERY template name, not
/// just ones MiniJinja's own extension-keyed default would recognize
/// (`.html`/`.htm`/`.xml`). A template registered under a name with no
/// such extension is the exact shape the old TODO left unguarded.
#[test]
fn autoescape_applies_regardless_of_template_name() {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    engine
        .add_template("snippet.txt".to_owned(), "{{ x }}".to_owned())
        .expect("add_template");

    let out = engine
        .render("snippet.txt", &Ctx { x: "<script>" })
        .expect("render");

    assert_eq!(out, "&lt;script&gt;");
    assert!(!out.contains("<script>"), "{out}");
}

/// `has_template` reports exactly the registered names — the switch the serve layer uses
/// to fall back when a theme omits an optional template (`404.html`).
#[test]
fn has_template_reports_only_registered_names() {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    engine
        .add_template("404.html".to_owned(), "gone".to_owned())
        .expect("add_template");
    assert!(engine.has_template("404.html"));
    assert!(!engine.has_template("500.html"));
}

/// `asset_url` maps a shipped path to its URL and fails the render, naming the path, for
/// one the theme does not ship.
#[test]
fn asset_url_resolves_shipped_paths_and_rejects_others() {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    engine.set_asset_urls(BTreeMap::from([(
        "css/site.css".to_owned(),
        "/_fp/theme/t/v1/css/site.css".to_owned(),
    )]));
    engine
        .add_template(
            "ok".to_owned(),
            "{{ asset_url('css/site.css') }}".to_owned(),
        )
        .expect("add_template");
    engine
        .add_template(
            "missing".to_owned(),
            "{{ asset_url('css/gone.css') }}".to_owned(),
        )
        .expect("add_template");
    assert_eq!(
        engine.render("ok", &Ctx { x: "" }).expect("render"),
        "/_fp/theme/t/v1/css/site.css"
    );
    let err = engine
        .render("missing", &Ctx { x: "" })
        .expect_err("a missing asset fails the render")
        .to_string();
    assert!(err.contains("css/gone.css"), "{err}");
}

/// Same assertion through a canonical `.html`-named template, so the
/// unconditional callback is proven not to have REGRESSED the ordinary
/// case while fixing the non-`.html` one.
#[test]
fn autoescape_still_applies_to_html_named_templates() {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    engine
        .add_template("page.html".to_owned(), "{{ x }}".to_owned())
        .expect("add_template");

    let out = engine
        .render("page.html", &Ctx { x: "<script>" })
        .expect("render");

    assert_eq!(out, "&lt;script&gt;");
}

/// The listing excerpt length is unset on a new engine, kept once set, and carried over to a
/// copy made for other asset URLs (the theme preview renders through such a copy).
#[test]
fn listing_excerpt_chars_is_carried_by_asset_url_copies() {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    assert_eq!(engine.listing_excerpt_chars(), None);
    engine.set_listing_excerpt_chars(270);
    assert_eq!(engine.listing_excerpt_chars(), Some(270));
    let copy = engine.with_asset_urls(BTreeMap::new());
    assert_eq!(copy.listing_excerpt_chars(), Some(270));
}
