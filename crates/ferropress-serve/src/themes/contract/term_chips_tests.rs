//! [`Check::TermChips`]'s two branches: a theme whose rows show chips, and one declaring
//! `[listing] terms = false`.

use std::collections::BTreeMap;

use super::check;
use super::term_chips::term_chips;
use super::tests::{failing, minimal, minimal_with, minimal_with_files};
use super::*;
use crate::themes::files::ThemeFiles;
use crate::themes::load::load_theme_detailed;

/// The example theme's chip list on a listing row.
const ROW_CHIPS: &str = r#"{% if post.terms %}<ul class="terms">{% for term in post.terms %}<li><a href="{{ term.href }}" class="term">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}"#;

/// The edit that makes the example theme declare `[listing] terms = false`.
const DECLARE: (&str, &str, &str) = (
    "theme.toml",
    "[menus]",
    "[listing]\nterms = false\n\n[menus]",
);

/// The example theme declaring `[listing] terms = false`, with `home.html`'s chip list
/// replaced by `row_terms`.
fn declaring_no_row_terms(row_terms: &str) -> ThemeUnderCheck {
    minimal_with_files(&[DECLARE, ("home.html", ROW_CHIPS, row_terms)])
}

/// A small theme declaring `[listing] terms = false` whose `home.html` and `404.html` are
/// given: `404.html` stands for a partial, the only other template `home.html` can include
/// or import. `extra_manifest` is appended to its `theme.toml`.
fn declaring_with_partial(home: &str, partial: &str, extra_manifest: &str) -> ThemeUnderCheck {
    let manifest = format!("id = \"partial\"\n[listing]\nterms = false\n{extra_manifest}");
    let base = "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>";
    let plain = "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}";
    let files: BTreeMap<String, Vec<u8>> = [
        ("theme.toml", manifest.as_str()),
        ("base.html", base),
        ("single.html", plain),
        ("page-wide.html", plain),
        ("home.html", home),
        ("404.html", partial),
    ]
    .into_iter()
    .map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()))
    .collect();
    let loaded = load_theme_detailed(ThemeFiles::new(files).expect("admissible"))
        .unwrap_or_else(|e| panic!("{}", e.message));
    ThemeUnderCheck::from_sources(&loaded.id, &loaded.sources).expect("builds")
}

/// The subjects of `term_chips`'s findings on `theme`, sorted, leaving out the small themes'
/// `single.html` (which shows no chips, and is not what these tests are about).
fn subjects(theme: &ThemeUnderCheck) -> Vec<String> {
    let mut subjects: Vec<_> = term_chips(theme)
        .into_iter()
        .filter(|f| f.subject != "single")
        .map(|f| format!("{}: {}", f.template, f.subject))
        .collect();
    subjects.sort();
    subjects
}

/// Every render-comparison subject on `home.html`, plus `static_in` for the scan's finding.
fn all_shapes_and_scan_in(static_in: &str) -> Vec<String> {
    let mut all: Vec<_> = [
        "front page",
        "front page 2",
        "term archive",
        "date archive",
        "author archive",
    ]
    .iter()
    .map(|s| format!("home.html: {s}"))
    .chain(std::iter::once(format!(
        "{static_in}: row terms in template code"
    )))
    .collect();
    all.sort();
    all
}

#[test]
fn a_declared_theme_whose_rows_show_no_terms_passes() {
    let theme = declaring_no_row_terms("");
    assert!(!theme.listing_terms);
    assert_eq!(term_chips(&theme), Vec::new());
    let report = check(&theme);
    assert!(report.passed(), "{report}");
}

#[test]
fn an_undeclared_theme_whose_rows_show_no_terms_fails() {
    let theme = minimal_with("home.html", ROW_CHIPS, "");
    assert!(theme.listing_terms, "the example theme does not declare");
    let findings = failing(&theme, Check::TermChips);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "listing row");
    assert!(
        findings[0].message.contains("terms = false"),
        "{findings:?}"
    );
}

#[test]
fn a_declared_theme_whose_rows_still_show_chips_fails_every_way() {
    let theme = declaring_no_row_terms(ROW_CHIPS);
    assert_eq!(subjects(&theme), all_shapes_and_scan_in("home.html"));
    let scan = term_chips(&theme)
        .into_iter()
        .find(|f| f.subject == "row terms in template code")
        .unwrap();
    assert!(scan.message.contains("line 21"), "{}", scan.message);
}

/// Showing the terms wrongly (names without links), or only to toggle a class, is still
/// reading them: the declaration does not hide it.
#[test]
fn a_declared_theme_whose_rows_show_broken_chips_or_toggle_on_them_fails() {
    for row_terms in [
        "{% for term in post.terms %}<span>{{ term.name }}</span>{% endfor %}",
        r#"{% if post.terms %}<i class="has-terms"></i>{% endif %}"#,
    ] {
        let theme = declaring_no_row_terms(row_terms);
        assert_eq!(
            subjects(&theme),
            all_shapes_and_scan_in("home.html"),
            "{row_terms}"
        );
    }
}

/// Chips on only some branches of the listing are still found by the render: on archives
/// only, on page 2 only, on the rows past the ones shown in full (the example theme's excerpt
/// branch), on rows with a read-more break, and only with three chips.
#[test]
fn a_declared_theme_showing_chips_on_one_branch_fails() {
    let broken = "{% for term in post.terms %}<span>{{ term.name }}</span>{% endfor %}";
    let cases = [
        (
            "{% if archive %}",
            vec!["author archive", "date archive", "term archive"],
        ),
        (
            r#"{% if archive and archive.kind == "author" %}"#,
            vec!["author archive"],
        ),
        (
            r#"{% if archive and archive.kind == "date" %}"#,
            vec!["date archive"],
        ),
        ("{% if pager and pager.page > 1 %}", vec!["front page 2"]),
        (
            "{% if loop.index > theme_settings.home_full_posts %}",
            vec![
                "author archive",
                "date archive",
                "front page",
                "front page 2",
                "term archive",
            ],
        ),
        (
            "{% if post.has_more %}",
            vec![
                "author archive",
                "date archive",
                "front page",
                "front page 2",
                "term archive",
            ],
        ),
        (
            "{% if post.terms | length > 2 %}",
            vec![
                "author archive",
                "date archive",
                "front page",
                "front page 2",
                "term archive",
            ],
        ),
    ];
    for (gate, rendered) in cases {
        let theme = declaring_no_row_terms(&format!("{gate}{broken}{{% endif %}}"));
        let mut expected: Vec<_> = rendered
            .iter()
            .map(|s| format!("home.html: {s}"))
            .chain(std::iter::once(
                "home.html: row terms in template code".to_owned(),
            ))
            .collect();
        expected.sort();
        assert_eq!(subjects(&theme), expected, "{gate}");
    }
}

/// Chips behind an option that defaults off never render under the check, which renders
/// with the declared defaults: the scan still finds them.
#[test]
fn a_declared_theme_showing_chips_behind_an_option_that_defaults_off_fails() {
    let home = "{% extends \"base.html\" %}{% block main %}{% for post in posts %}\
                <h2>{{ post.title }}</h2>{% if theme_settings.show_terms %}\
                {% for term in post.terms %}<span>{{ term.name }}</span>{% endfor %}\
                {% endif %}{% endfor %}{% endblock %}";
    let theme = declaring_with_partial(
        home,
        "<p>Not found</p>",
        "[settings.show_terms]\ntype = \"boolean\"\nlabel = \"Show terms\"\ndefault = false\n",
    );
    assert_eq!(subjects(&theme), ["home.html: row terms in template code"]);
}

/// Rows that read their terms through an included partial, or a macro imported from one,
/// are found both ways; through an include whose name is computed, which the scan cannot
/// follow, the render still finds them.
#[test]
fn a_declared_theme_whose_rows_read_terms_in_a_partial_fails() {
    let rows = |inner: &str| {
        format!(
            "{{% extends \"base.html\" %}}{{% block main %}}{{% for post in posts %}}\
             <h2>{{{{ post.title }}}}</h2>{inner}{{% endfor %}}{{% endblock %}}"
        )
    };
    let chips = "{% if post is defined %}{% for term in post.terms %}\
                 <a href=\"{{ term.href }}\">{{ term.name }}</a>{% endfor %}{% endif %}";
    let included = declaring_with_partial(&rows(r#"{% include "404.html" %}"#), chips, "");
    assert_eq!(subjects(&included), all_shapes_and_scan_in("404.html"));

    let imported = declaring_with_partial(
        &format!(
            "{{% import \"404.html\" as parts %}}{}",
            rows("{{ parts.chips(post) }}")
        ),
        "{% macro chips(post) %}{% for term in post.terms %}<span>{{ term.name }}</span>\
         {% endfor %}{% endmacro %}<p>Not found</p>",
        "",
    );
    assert_eq!(subjects(&imported), all_shapes_and_scan_in("404.html"));

    let computed = declaring_with_partial(
        &rows(r#"{% set partial = "404" ~ ".html" %}{% include partial %}"#),
        chips,
        "",
    );
    let mut rendered = all_shapes_and_scan_in("404.html");
    rendered.retain(|s| !s.ends_with("row terms in template code"));
    assert_eq!(subjects(&computed), rendered);

    // A partial that shows nothing from the rows' terms passes.
    let unrelated = declaring_with_partial(
        &rows(r#"{% include "404.html" %}"#),
        "<span>partial</span>",
        "",
    );
    assert_eq!(subjects(&unrelated), Vec::<String>::new());
}

/// The declaration is about listing rows: a single page without chips still fails.
#[test]
fn the_declaration_does_not_exempt_the_single_page() {
    let theme = minimal_with_files(&[
        DECLARE,
        ("home.html", ROW_CHIPS, ""),
        (
            "single.html",
            "{% for term in terms %}",
            r#"{% for term in terms | selectattr("taxonomy", "eq", "no-such-taxonomy") %}"#,
        ),
    ]);
    let findings = failing(&theme, Check::TermChips);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "single");
}

/// The example theme, undeclared, is held to showing row chips.
#[test]
fn the_example_theme_is_still_held_to_showing_row_chips() {
    let theme = minimal();
    assert!(theme.listing_terms);
    assert_eq!(term_chips(&theme), Vec::new());
}
