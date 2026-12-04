//! Theme-declared settings: the `[settings]` manifest table, strict validation of
//! declarations and values, `theme_settings` in templates, and live rebuilds on a change.

use std::path::Path;

use serde_json::json;

use super::samples::sample_context;
use super::settings::{RawSettings, ThemeSettingKind, ThemeSettings, undeclared_references};
use super::tests::write_theme;
use super::*;

/// Parse a manifest's `[settings]` from TOML text (the table's body, without the header).
fn parse(toml_text: &str) -> Result<ThemeSettings, String> {
    #[derive(serde::Deserialize)]
    struct Wrapper {
        settings: Option<RawSettings>,
    }
    let wrapper: Wrapper = toml::from_str(toml_text).map_err(|e| e.to_string())?;
    ThemeSettings::from_manifest(wrapper.settings)
}

const ALL_KINDS: &str = r#"
[settings.home_full_posts]
type = "integer"
label = "Posts shown in full"
help = "  How many.  "
default = 2
min = 0
max = 10

[settings.layout]
type = "select"
label = "Layout"
default = "wide"
options = [{ value = "wide", label = "Wide" }, { value = "narrow", label = "Narrow" }]

[settings.show_bylines]
type = "boolean"
label = "Show bylines"
default = true

[settings.footer_note]
type = "text"
label = "Footer note"
default = "Thanks for reading"
max_length = 40
"#;

#[test]
fn every_kind_parses_in_declaration_order() {
    let settings = parse(ALL_KINDS).expect("valid settings parse");
    let keys: Vec<&str> = settings.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(
        keys,
        ["home_full_posts", "layout", "show_bylines", "footer_note"],
        "the admin form lists options in the order the manifest declares them"
    );
    let first = settings.get("home_full_posts").unwrap();
    assert_eq!(first.kind, ThemeSettingKind::Integer { min: 0, max: 10 });
    assert_eq!(first.help.as_deref(), Some("How many."));
    assert_eq!(
        settings.defaults(),
        *json!({"home_full_posts": 2, "layout": "wide", "show_bylines": true,
                "footer_note": "Thanks for reading"})
        .as_object()
        .unwrap()
    );
    assert_eq!(parse("").unwrap(), ThemeSettings::default());
}

#[test]
fn a_bad_declaration_is_refused_with_the_option_named() {
    let cases = [
        (
            "[settings.x]\ntype = \"colour\"\nlabel = \"X\"\ndefault = 1",
            "unknown type",
        ),
        (
            "[settings.x]\ntype = \"integer\"\nlabel = \"X\"\ndefault = 1\nmin = 0",
            "both `min` and `max`",
        ),
        (
            "[settings.x]\ntype = \"integer\"\nlabel = \"X\"\ndefault = 1\nmin = 5\nmax = 1",
            "greater than",
        ),
        (
            "[settings.x]\ntype = \"integer\"\nlabel = \"X\"\ndefault = 11\nmin = 0\nmax = 10",
            "`default`",
        ),
        (
            "[settings.x]\ntype = \"integer\"\nlabel = \"X\"\ndefault = \"2\"\nmin = 0\nmax = 10",
            "`default`",
        ),
        (
            "[settings.x]\ntype = \"select\"\nlabel = \"X\"\ndefault = \"a\"\noptions = []",
            "at least one",
        ),
        (
            "[settings.x]\ntype = \"select\"\nlabel = \"X\"\ndefault = \"c\"\noptions = [{ value = \"a\", label = \"A\" }]",
            "`default`",
        ),
        (
            "[settings.x]\ntype = \"select\"\nlabel = \"X\"\ndefault = \"a\"\noptions = [{ value = \"a\", label = \"A\" }, { value = \"a\", label = \"B\" }]",
            "listed twice",
        ),
        (
            "[settings.x]\ntype = \"select\"\nlabel = \"X\"\ndefault = \" a\"\noptions = [{ value = \" a\", label = \"A\" }]",
            "leading or trailing spaces",
        ),
        (
            "[settings.x]\ntype = \"boolean\"\nlabel = \"X\"\ndefault = true\nmin = 1",
            "does not apply",
        ),
        (
            "[settings.x]\ntype = \"boolean\"\nlabel = \"  \"\ndefault = true",
            "`label` is blank",
        ),
        (
            "[settings.x]\ntype = \"text\"\nlabel = \"X\"\ndefault = \"far too long\"\nmax_length = 3",
            "`default`",
        ),
        (
            "[settings.x]\ntype = \"text\"\nlabel = \"X\"\ndefault = \"\"\nmax_length = 0",
            "max_length",
        ),
        (
            "[settings.\"bad-key\"]\ntype = \"boolean\"\nlabel = \"X\"\ndefault = true",
            "invalid key",
        ),
        (
            "[settings.\"9lives\"]\ntype = \"boolean\"\nlabel = \"X\"\ndefault = true",
            "invalid key",
        ),
        (
            "[settings.x]\ntype = \"boolean\"\nlabel = \"X\"\ndefault = true\ncolor = 1",
            "unknown field",
        ),
        (
            "[settings.x]\ntype = \"boolean\"\nlabel = \"X\"",
            "missing field `default`",
        ),
    ];
    for (toml_text, expected) in cases {
        let err = parse(toml_text).expect_err(toml_text);
        assert!(
            err.contains(expected),
            "{toml_text:?}: {err:?} should mention {expected:?}"
        );
        if !err.contains("unknown field") && !err.contains("missing field") {
            assert!(err.starts_with("settings."), "{err:?} names the option");
        }
    }
}

#[test]
fn values_are_validated_strictly_never_clamped() {
    let settings = parse(ALL_KINDS).unwrap();
    let check = |key: &str, value: serde_json::Value| settings.get(key).unwrap().validate(&value);
    assert_eq!(check("home_full_posts", json!(10)), Ok(json!(10)));
    assert!(
        check("home_full_posts", json!(11))
            .unwrap_err()
            .contains("outside 0..=10")
    );
    assert!(check("home_full_posts", json!(-1)).is_err());
    assert!(check("home_full_posts", json!(2.5)).is_err());
    // The admin's number field sends every number as a float: a whole one counts, and is
    // stored as an integer.
    assert_eq!(check("home_full_posts", json!(3.0)), Ok(json!(3)));
    assert!(check("home_full_posts", json!(1e30)).is_err());
    assert!(check("home_full_posts", json!("2")).is_err());
    assert_eq!(check("layout", json!("narrow")), Ok(json!("narrow")));
    assert!(
        check("layout", json!("huge"))
            .unwrap_err()
            .contains("not one of")
    );
    assert_eq!(check("show_bylines", json!(false)), Ok(json!(false)));
    assert!(check("show_bylines", json!("false")).is_err());
    assert_eq!(check("footer_note", json!("Bye")), Ok(json!("Bye")));
    assert!(check("footer_note", json!("x".repeat(41))).is_err());
    assert!(check("footer_note", json!("two\nlines")).is_err());
}

#[test]
fn resolve_takes_each_themes_own_valid_values_else_the_defaults() {
    let settings = parse(ALL_KINDS).unwrap();
    let stored = json!({
        "theme.minimal.home_full_posts": 5,
        "theme.minimal.layout": "gone",          // no longer an option: the default stands
        "theme.other.show_bylines": false,       // another theme's value: not this theme's
    });
    let resolved = settings.resolve("minimal", stored.as_object().unwrap());
    assert_eq!(resolved["home_full_posts"], json!(5));
    assert_eq!(resolved["layout"], json!("wide"));
    assert_eq!(resolved["show_bylines"], json!(true));
}

#[test]
fn saved_lists_only_this_themes_valid_stored_options() {
    let settings = parse(ALL_KINDS).unwrap();
    let stored = json!({
        "theme.minimal.footer_note": "Bye",
        "theme.minimal.home_full_posts": 2,      // saved, even though it equals the default
        "theme.minimal.layout": "gone",          // no longer valid: templates see the default
        "theme.minimal.colour": "red",           // no longer declared
        "theme.other.show_bylines": false,       // another theme's
    });
    // Declaration order, not storage order.
    assert_eq!(
        settings.saved("minimal", stored.as_object().unwrap()),
        ["home_full_posts", "footer_note"]
    );
    assert!(
        settings
            .saved("minimal", &serde_json::Map::new())
            .is_empty()
    );
}

#[test]
fn undeclared_references_are_named() {
    let settings = parse(ALL_KINDS).unwrap();
    let vars: Vec<String> = [
        "theme_settings.layout",
        "theme_settings.missing",
        "theme_settings.missing.deeper",
        "theme_settings",
        "posts",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(undeclared_references(&vars, &settings), ["missing"]);
}

/// A theme `id` under `themes` whose manifest declares `manifest_settings` and whose home
/// template is `home`.
fn write_theme_with(themes: &Path, id: &str, manifest_settings: &str, home: &str) {
    write_theme(themes, id, "M");
    let dir = themes.join(id);
    std::fs::write(
        dir.join("theme.toml"),
        format!("id = \"{id}\"\nname = \"{id} theme\"\n{manifest_settings}"),
    )
    .unwrap();
    std::fs::write(dir.join("home.html"), home).unwrap();
}

const COUNT_HOME: &str = "{% extends \"base.html\" %}{% block main %}<p class=\"n\">{{ theme_settings.count }}</p>{% endblock %}";
const COUNT_SETTING: &str =
    "[settings.count]\ntype = \"integer\"\nlabel = \"Count\"\ndefault = 2\nmin = 0\nmax = 9\n";

fn render_home(handle: &ThemeHandle) -> String {
    handle
        .current()
        .render("home.html", &sample_context(true, json!([])))
        .expect("home renders")
}

#[test]
fn a_theme_reading_an_undeclared_option_is_rejected_at_load() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme_with(tmp.path(), "good", COUNT_SETTING, COUNT_HOME);
    write_theme_with(
        tmp.path(),
        "typo",
        COUNT_SETTING,
        &COUNT_HOME.replace(".count", ".cuont"),
    );
    write_theme_with(
        tmp.path(),
        "bad",
        "[settings.count]\ntype = \"integer\"\n",
        COUNT_HOME,
    );
    let registry = ThemeRegistry::load_dir(tmp.path());
    let ids: Vec<String> = registry.choices().into_iter().map(|c| c.value).collect();
    assert!(ids.contains(&"good".to_owned()), "{ids:?}");
    assert!(
        !ids.contains(&"typo".to_owned()),
        "a typo'd option name rejects the theme"
    );
    assert!(
        !ids.contains(&"bad".to_owned()),
        "a bad declaration rejects the theme"
    );

    let err = super::files::ThemeFiles::read_dir(&tmp.path().join("typo"))
        .and_then(super::load::load_theme)
        .err()
        .expect("the typo theme fails to load");
    assert!(
        err.contains("home.html reads theme_settings.cuont") && err.contains("[settings]"),
        "{err}"
    );
}

#[test]
fn templates_see_defaults_then_stored_values_live() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme_with(tmp.path(), "counter", COUNT_SETTING, COUNT_HOME);
    write_theme_with(tmp.path(), "other", COUNT_SETTING, COUNT_HOME);
    let handle = ThemeHandle::new(ThemeRegistry::load_dir(tmp.path()), "counter").unwrap();
    assert!(
        render_home(&handle).contains("<p class=\"n\">2</p>"),
        "the default"
    );

    let stored = json!({"theme.counter.count": 7, "theme.other.count": 4});
    handle.set_stored_values(stored.as_object().unwrap().clone());
    assert!(
        render_home(&handle).contains("<p class=\"n\">7</p>"),
        "the stored value, live"
    );

    // Switching keeps each theme's own value.
    handle.swap_to("other");
    assert!(render_home(&handle).contains("<p class=\"n\">4</p>"));
    handle.swap_to("counter");
    assert!(render_home(&handle).contains("<p class=\"n\">7</p>"));

    // An out-of-range stored value (written before the theme narrowed its range, say) falls
    // back to the default rather than reaching the template.
    let stored = json!({"theme.counter.count": 99});
    handle.set_stored_values(stored.as_object().unwrap().clone());
    assert!(render_home(&handle).contains("<p class=\"n\">2</p>"));
}

#[test]
fn an_unrelated_value_change_keeps_the_same_engine() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme_with(tmp.path(), "counter", COUNT_SETTING, COUNT_HOME);
    let handle = ThemeHandle::new(ThemeRegistry::load_dir(tmp.path()), "counter").unwrap();
    let before = handle.current();
    let stored = json!({"theme.someone-else.count": 5});
    handle.set_stored_values(stored.as_object().unwrap().clone());
    assert!(
        std::sync::Arc::ptr_eq(&before, &handle.current()),
        "another theme's value does not rebuild the rendered theme"
    );
}

#[test]
fn the_form_schema_mirrors_the_declaration() {
    let schema = parse(ALL_KINDS).unwrap().form_schema();
    let fields: Vec<_> = schema.fields().collect();
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[0].key, "home_full_posts");
    assert!(matches!(
        fields[0].widget,
        ferropress_render_form::ControlKind::Number {
            min: Some(0.0),
            max: Some(10.0),
            step: Some(1.0),
            ..
        }
    ));
    assert!(matches!(
        fields[1].widget,
        ferropress_render_form::ControlKind::Select { .. }
    ));
    assert!(matches!(
        fields[2].widget,
        ferropress_render_form::ControlKind::Toggle { .. }
    ));
    assert!(matches!(
        fields[3].widget,
        ferropress_render_form::ControlKind::Text { .. }
    ));
    // A text option states its length limit in the help line (the form enforces none).
    assert!(
        fields[3]
            .help
            .as_deref()
            .is_some_and(|h| h.ends_with("At most 40 characters.")),
        "{:?}",
        fields[3].help
    );
    assert!(ThemeSettings::default().form_schema().sections.is_empty());
}
