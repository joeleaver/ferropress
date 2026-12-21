//! [`Check::TermChips`]: a page's term chips surface somewhere on a single page and, unless the
//! theme declares that its listing rows show no terms, on a listing row, whatever markup the
//! theme gives them.
//!
//! The probe hands a category-like chip (`hierarchical: true`) and a tag-like one
//! (`hierarchical: false`), each shaped exactly like a real chip
//! ([`crate::content::sample_chip`]), and passes when at least one surfaces its name AND href:
//! a theme may show only one kind (the WordPress look files a post under its categories and
//! leaves tags off listings), but it must show the terms it filters for. The probe hrefs are
//! slash-free: MiniJinja escapes `/` in `.html` templates, and the check only cares that the
//! value passed through.
//!
//! Some WordPress themes show no terms on their listings at all. A theme reproducing one says
//! so in its manifest (`[listing] terms = false`), and its rows are then held to the opposite
//! rule: on the front page, a term archive and a date archive, a row's output must be the same with the
//! probe chips as with none. The declaration is the only way out of the chip requirement, and
//! it is checked, so a theme whose rows read their terms in any way (a partial include, a
//! macro, a filter, a class toggled on `post.terms`) cannot skip the check silently: it either
//! shows a chip's name and link, or it shows nothing that depends on them. The single page is
//! checked either way: the declaration is about listing rows only.

use serde_json::Value;

use super::checks::Findings;
use super::{Check, Finding, ThemeUnderCheck, probes};
use crate::templates::{HOME_TEMPLATE, SINGLE_TEMPLATE};

/// The probe chips, `(name, href, taxonomy, hierarchical)`.
const PROBES: [(&str, &str, &str, bool); 2] = [
    (
        "Contract-Probe-Category-Name-k3n8x1",
        "contract-probe-category-href-k3n8x1",
        "category",
        true,
    ),
    (
        "Contract-Probe-Tag-Name-p5w2d7",
        "contract-probe-tag-href-p5w2d7",
        "tag",
        false,
    ),
];

/// The probe chips as a `terms` value.
fn chips() -> Value {
    Value::Array(
        PROBES
            .iter()
            .map(|&(name, href, taxonomy, hierarchical)| {
                crate::content::sample_chip(name, href, taxonomy, hierarchical)
            })
            .collect(),
    )
}

/// Whether `html` shows the name and href of at least one probe chip.
fn surfaced(html: &str) -> bool {
    PROBES
        .iter()
        .any(|(name, href, ..)| html.contains(name) && html.contains(href))
}

/// A listing row whose post has `terms`.
fn row_with(terms: Value) -> Value {
    let mut row = probes::row();
    row["terms"] = terms;
    row
}

pub(super) fn term_chips(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::TermChips);
    let mut single = probes::single_with_byline();
    single["terms"] = chips();
    if let Some(html) = f.render(SINGLE_TEMPLATE, "single", &single)
        && !surfaced(&html)
    {
        f.push(
            SINGLE_TEMPLATE,
            "single",
            "must surface the name AND href of at least one injected chip (a category-like or \
             a tag-like one) somewhere"
                .to_owned(),
            Some(&html),
        );
    }

    if theme.listing_terms {
        rows_show_chips(&mut f);
    } else {
        rows_show_no_terms(&mut f);
    }
    f.into_vec()
}

/// A theme whose rows show terms: a front-page row surfaces a chip.
fn rows_show_chips(f: &mut Findings) {
    let home = probes::home(vec![row_with(chips())], 1);
    if let Some(html) = f.render(HOME_TEMPLATE, "listing row", &home)
        && !surfaced(&html)
    {
        f.push(
            HOME_TEMPLATE,
            "listing row",
            "a listing row must surface the name AND href of at least one injected chip (a \
             category-like or a tag-like one) somewhere; a theme whose rows show no terms \
             declares `[listing] terms = false`"
                .to_owned(),
            Some(&html),
        );
    }
}

/// A listing shape: the context a listing with this one row renders with.
type Shape = fn(Value) -> Value;

/// A theme declaring `[listing] terms = false`: on the front page, a term archive and a date
/// archive, a row renders the same with the probe chips as with none.
fn rows_show_no_terms(f: &mut Findings) {
    let shapes: [(&str, Shape); 3] = [
        ("listing row", |row| probes::home(vec![row], 1)),
        ("archive listing row", |row| {
            probes::archive("Sample Term", None, vec![row], 1, Value::Null)
        }),
        ("date archive listing row", |row| {
            let mut ctx = probes::home(vec![row], 1);
            ctx["is_home"] = false.into();
            ctx["archive"] = probes::date_archive_heading("March 2024", 1);
            ctx
        }),
    ];
    for (subject, shape) in shapes {
        let without = f.render(
            HOME_TEMPLATE,
            &format!("{subject} without terms"),
            &shape(row_with(Value::Array(Vec::new()))),
        );
        let with = f.render(HOME_TEMPLATE, subject, &shape(row_with(chips())));
        if let (Some(without), Some(with)) = (without, with)
            && with != without
        {
            f.push(
                HOME_TEMPLATE,
                subject,
                "the theme declares `[listing] terms = false`, but a listing row's output \
                 changes with its post's terms: show none of them, or remove the declaration \
                 so the row's chips are checked"
                    .to_owned(),
                Some(&with),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::check;
    use super::super::tests::{failing, minimal, minimal_with, minimal_with_files};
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
    /// or import.
    fn declaring_with_partial(home: &str, partial: &str) -> ThemeUnderCheck {
        let base = "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>";
        let plain = "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}";
        let files: BTreeMap<String, Vec<u8>> = [
            ("theme.toml", "id = \"partial\"\n[listing]\nterms = false\n"),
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

    /// The listing-row findings of `term_chips` (the small themes' `single.html` shows no
    /// chips, which is not what these tests are about).
    fn row_findings(theme: &ThemeUnderCheck) -> Vec<String> {
        term_chips(theme)
            .into_iter()
            .filter(|f| f.template == HOME_TEMPLATE)
            .map(|f| f.subject)
            .collect()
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
        let findings = failing(&theme, Check::TermChips);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].subject, "listing row");
        assert!(
            findings[0].message.contains("terms = false"),
            "{findings:?}"
        );
    }

    #[test]
    fn a_declared_theme_whose_rows_still_show_chips_fails() {
        let findings = failing(&declaring_no_row_terms(ROW_CHIPS), Check::TermChips);
        let subjects: Vec<_> = findings.iter().map(|f| f.subject.as_str()).collect();
        assert_eq!(
            subjects,
            [
                "listing row",
                "archive listing row",
                "date archive listing row"
            ]
        );
    }

    /// Showing the terms wrongly (names without links) is still reading them: the
    /// declaration does not hide it.
    #[test]
    fn a_declared_theme_whose_rows_show_broken_chips_fails() {
        let theme = declaring_no_row_terms(
            "{% for term in post.terms %}<span>{{ term.name }}</span>{% endfor %}",
        );
        assert_eq!(failing(&theme, Check::TermChips).len(), 3);
    }

    /// A class toggled on whether the row has terms reads them too.
    #[test]
    fn a_declared_theme_toggling_markup_on_row_terms_fails() {
        let theme =
            declaring_no_row_terms(r#"{% if post.terms %}<i class="has-terms"></i>{% endif %}"#);
        assert_eq!(failing(&theme, Check::TermChips).len(), 3);
    }

    /// Terms shown only on archive rows are caught on the archives.
    #[test]
    fn a_declared_theme_showing_terms_only_on_archives_fails() {
        let theme = declaring_no_row_terms(&format!("{{% if archive %}}{ROW_CHIPS}{{% endif %}}"));
        let findings = failing(&theme, Check::TermChips);
        let subjects: Vec<_> = findings.iter().map(|f| f.subject.as_str()).collect();
        assert_eq!(
            subjects,
            ["archive listing row", "date archive listing row"]
        );
        let theme = declaring_no_row_terms(&format!(
            "{{% if archive and archive.kind == \"date\" %}}{ROW_CHIPS}{{% endif %}}"
        ));
        let findings = failing(&theme, Check::TermChips);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].subject, "date archive listing row");
    }

    /// Rows that read their terms through an included partial, or a macro imported from one,
    /// are caught: the check compares what renders rather than scanning `home.html`.
    #[test]
    fn a_declared_theme_whose_rows_read_terms_in_a_partial_fails() {
        let rows = |inner: &str| {
            format!(
                "{{% extends \"base.html\" %}}{{% block main %}}{{% for post in posts %}}\
                 <h2>{{{{ post.title }}}}</h2>{inner}{{% endfor %}}{{% endblock %}}"
            )
        };
        let included = declaring_with_partial(
            &rows(r#"{% include "404.html" %}"#),
            "{% if post is defined %}{% for term in post.terms %}\
             <a href=\"{{ term.href }}\">{{ term.name }}</a>{% endfor %}{% endif %}",
        );
        assert_eq!(
            row_findings(&included),
            [
                "listing row",
                "archive listing row",
                "date archive listing row"
            ]
        );
        let imported = declaring_with_partial(
            &format!(
                "{{% import \"404.html\" as parts %}}{}",
                rows("{{ parts.chips(post) }}")
            ),
            "{% macro chips(post) %}{% for term in post.terms %}<span>{{ term.name }}</span>\
             {% endfor %}{% endmacro %}<p>Not found</p>",
        );
        assert_eq!(
            row_findings(&imported),
            [
                "listing row",
                "archive listing row",
                "date archive listing row"
            ]
        );
        // The same partial that shows nothing from the row's terms passes.
        let unrelated =
            declaring_with_partial(&rows(r#"{% include "404.html" %}"#), "<span>partial</span>");
        assert_eq!(row_findings(&unrelated), Vec::<String>::new());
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

    #[test]
    fn the_example_theme_is_still_held_to_showing_row_chips() {
        assert!(minimal().listing_terms);
        let theme = minimal_with("home.html", ROW_CHIPS, "");
        assert!(theme.listing_terms);
    }
}
