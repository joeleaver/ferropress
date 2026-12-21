//! The contract checks themselves: the shipped themes pass, each check fails on a theme that
//! breaks it (naming the check and where), and base-vs-draft results warn only on what the base
//! already failed.

use std::path::{Path, PathBuf};

use ferropress_render_form::DEFAULT_THEME;
use ferropress_theme::{SandboxLimits, ThemeEngine};

use super::asset_refs::literal_asset_refs;
use super::*;

pub(super) fn example_theme_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal")
}

/// The bundled example theme, loaded through the registry as production loads it.
pub(super) fn minimal() -> ThemeUnderCheck {
    let registry = ThemeRegistry::load_dir(example_theme_dir().parent().unwrap());
    ThemeUnderCheck::from_registry(&registry, "minimal").expect("the example theme loads")
}

/// A copy of the example theme with `from` replaced by `to` in `file` (which must contain
/// `from`), loaded through the registry: a theme that still loads and passes the boot probe,
/// but breaks one contract rule.
pub(super) fn minimal_with(file: &str, from: &str, to: &str) -> ThemeUnderCheck {
    minimal_with_edits(file, &[(from, to)])
}

/// [`minimal_with`], with several `(from, to)` replacements applied in order.
fn minimal_with_edits(file: &str, edits: &[(&str, &str)]) -> ThemeUnderCheck {
    let edits: Vec<_> = edits.iter().map(|&(from, to)| (file, from, to)).collect();
    minimal_with_files(&edits)
}

/// [`minimal_with`], with `(file, from, to)` replacements in several files, in order.
pub(super) fn minimal_with_files(edits: &[(&str, &str, &str)]) -> ThemeUnderCheck {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dest = tmp.path().join("minimal");
    copy_dir(&example_theme_dir(), &dest);
    for (file, from, to) in edits {
        let path = dest.join(file);
        let source = std::fs::read_to_string(&path).unwrap();
        assert!(source.contains(from), "{file} must contain {from:?}");
        std::fs::write(&path, source.replace(from, to)).unwrap();
    }
    let registry = ThemeRegistry::load_dir(tmp.path());
    ThemeUnderCheck::from_registry(&registry, "minimal")
        .expect("the edited example theme must still load, so the contract check is what fails")
}

/// Copy the directory tree at `from` to `to`.
pub(crate) fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The findings of `check` on `theme`, which must have some.
pub(super) fn failing(theme: &ThemeUnderCheck, check: Check) -> Vec<Finding> {
    let report = check_only(theme, &[check]);
    assert!(!report.passed(), "`{check}` must fail on this theme");
    assert!(report.findings.iter().all(|f| f.check == check));
    report.findings
}

#[test]
fn the_built_in_theme_passes_every_check() {
    let theme = ThemeUnderCheck::from_registry(&ThemeRegistry::builtin(), DEFAULT_THEME).unwrap();
    let report = check(&theme);
    assert!(report.passed(), "{report}");
    assert_eq!(report.checks, Check::ALL);
}

#[test]
fn the_example_theme_passes_every_check() {
    let report = check(&minimal());
    assert!(report.passed(), "{report}");
}

#[test]
fn a_missing_pager_hook_fails_naming_the_hook() {
    let theme = minimal_with("home.html", " data-fp-next>", ">");
    let findings = failing(&theme, Check::PagerHooks);
    assert_eq!(findings.len(), 1, "{findings:?}");
    let f = &findings[0];
    assert_eq!(f.template, "home.html");
    assert_eq!(f.subject, "page 1 data-fp-next");
    assert!(f.message.contains("data-fp-next"), "{}", f.message);
}

#[test]
fn a_hook_on_the_last_page_fails() {
    let theme = minimal_with(
        "home.html",
        r#"{% if pager.older %}<a href="{{ pager.older }}" data-fp-next>"#,
        r#"<span data-fp-next></span>{% if pager.older %}<a href="{{ pager.older }}">"#,
    );
    let findings = failing(&theme, Check::PagerHooks);
    let subjects: Vec<&str> = findings.iter().map(|f| f.subject.as_str()).collect();
    assert_eq!(subjects, ["last page data-fp-next"]);
    assert!(
        findings[0].rendered.is_some(),
        "the finding carries the page"
    );
}

#[test]
fn a_literal_asset_url_to_a_missing_file_fails_naming_the_file() {
    let theme = minimal_with(
        "base.html",
        "</head>",
        "{% if false %}<link href=\"{{ asset_url('css/gone.css') }}\">\
         <script src=\"{{ asset_url('css/gone.css') }}\"></script>{% endif %}</head>",
    );
    let findings = failing(&theme, Check::AssetUrlsResolve);
    assert_eq!(
        findings.len(),
        1,
        "named twice, reported once: {findings:?}"
    );
    assert_eq!(findings[0].template, "base.html");
    assert_eq!(findings[0].subject, "asset css/gone.css");
}

#[test]
fn literal_asset_refs_finds_quoted_literals_only() {
    assert_eq!(
        literal_asset_refs(
            r#"<link href="{{ asset_url('css/a.css') }}"><img src="{{ asset_url( "img/b.png" ) }}">{{ asset_url(name) }}"#
        ),
        ["css/a.css", "img/b.png"]
    );
    assert_eq!(
        literal_asset_refs(
            "{# old: {{ asset_url('css/gone.css') }} #}{{ asset_url('css/a.css') }}{#- x -#}"
        ),
        ["css/a.css"],
        "commented-out references never render, so they are not checked"
    );
}

#[test]
fn an_escaped_widget_body_fails_naming_the_area() {
    let theme = minimal_with("base.html", "{{ w.html | safe }}", "{{ w.html }}");
    let findings = failing(&theme, Check::WidgetAreasRender);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "area sidebar");
}

#[test]
fn an_archive_name_never_shown_fails() {
    let theme = minimal_with(
        "home.html",
        "<h1>{{ archive.name }}</h1>",
        "<h1>Archive</h1>",
    );
    let findings = failing(&theme, Check::ArchiveIdentity);
    assert!(
        findings.iter().any(|f| f.subject == "archive name"),
        "{findings:?}"
    );
}

#[test]
fn a_date_archive_without_its_name_fails() {
    let theme = minimal_with(
        "home.html",
        "<h1>Posts from {{ archive.name }}</h1>",
        "<h1>Posts from the archive</h1>",
    );
    let findings = failing(&theme, Check::ArchiveIdentity);
    assert!(
        findings.iter().any(|f| f.subject == "date archive name"),
        "{findings:?}"
    );
    assert!(
        !findings.iter().any(|f| f.subject == "archive name"),
        "the term archive still shows its name: {findings:?}"
    );
}

#[test]
fn an_author_archive_without_its_name_fails() {
    let theme = minimal_with(
        "home.html",
        "{% elif archive.kind == \"author\" %}<h1>Posts by {{ archive.name }}</h1>",
        "{% elif archive.kind == \"author\" %}<h1>Posts by one author</h1>",
    );
    let findings = failing(&theme, Check::ArchiveIdentity);
    assert!(
        findings.iter().any(|f| f.subject == "author archive name"),
        "{findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|f| f.subject == "archive name" || f.subject == "date archive name"),
        "the other archives still show their names: {findings:?}"
    );
}

#[test]
fn a_listing_chip_without_its_name_fails() {
    let theme = minimal_with(
        "home.html",
        r#"class="term">{{ term.name }}</a>"#,
        r#"class="term">tag</a>"#,
    );
    let findings = failing(&theme, Check::TermChips);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "listing row");
}

/// The `categories-only` fixture: a theme whose chip loops keep only hierarchical
/// (category-like) chips, as a WordPress-look theme files a post under its categories.
fn categories_only() -> ThemeUnderCheck {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/themes/contract/fixtures");
    let registry = ThemeRegistry::load_dir(&dir);
    ThemeUnderCheck::from_registry(&registry, "categories-only")
        .expect("the categories-only fixture loads")
}

#[test]
fn a_theme_that_shows_only_category_chips_passes() {
    // It filters chips on the real `hierarchical` field, so it passes only while the probe
    // chips carry every field a real chip does.
    let report = check(&categories_only());
    assert!(
        report.passed(),
        "{:?}",
        report.findings_of(Check::TermChips).collect::<Vec<_>>()
    );
}

#[test]
fn a_theme_that_filters_out_every_chip_fails() {
    let theme = minimal_with(
        "home.html",
        "{% for term in post.terms %}",
        r#"{% for term in post.terms | selectattr("taxonomy", "eq", "no-such-taxonomy") %}"#,
    );
    let findings = failing(&theme, Check::TermChips);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "listing row");
}

#[test]
fn a_single_page_that_filters_out_every_chip_fails() {
    let theme = minimal_with(
        "single.html",
        "{% for term in terms %}",
        r#"{% for term in terms | selectattr("taxonomy", "eq", "no-such-taxonomy") %}"#,
    );
    let findings = failing(&theme, Check::TermChips);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "single");
}

#[test]
fn a_search_mount_without_a_backend_fails() {
    let theme = minimal_with(
        "base.html",
        r#"<header class="site-head">"#,
        r#"<header class="site-head"><div id='fp-search'></div>"#,
    );
    let findings = failing(&theme, Check::SearchOmittedWithoutBackend);
    // base.html frames every page shape: single, page-wide, the showcase page template, front
    // page, archive, the 404, the form result page and the search results page.
    assert_eq!(findings.len(), 8, "{findings:?}");
}

#[test]
fn an_escaped_listing_body_fails() {
    let theme = minimal_with("home.html", "{{ post.body | safe }}", "{{ post.body }}");
    let findings = failing(&theme, Check::ListingBodyUnescaped);
    let subjects: Vec<&str> = findings.iter().map(|f| f.subject.as_str()).collect();
    assert_eq!(subjects, ["front page", "archive"]);
}

/// A theme straight from sources, bypassing the registry's boot probe, so a template that
/// fails to render can reach the checks.
fn bare_theme(page_wide: &str) -> ThemeUnderCheck {
    bare_theme_declaring(page_wide, &[])
}

/// [`bare_theme`] that also declares page templates, each `(name, source)`.
fn bare_theme_declaring(page_wide: &str, declared: &[(&str, &str)]) -> ThemeUnderCheck {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    let base = "<!doctype html>{% block main %}{% endblock %}";
    let child = r#"{% extends "base.html" %}{% block main %}ok{% endblock %}"#;
    for (name, source) in [
        ("base.html", base),
        ("single.html", child),
        ("home.html", child),
        ("page-wide.html", page_wide),
    ] {
        engine
            .add_template(name.to_owned(), source.to_owned())
            .unwrap();
    }
    for (name, source) in declared {
        engine
            .add_template(format!("page-{name}.html"), (*source).to_owned())
            .unwrap();
    }
    ThemeUnderCheck {
        id: "bare".to_owned(),
        engine,
        widget_areas: Vec::new(),
        page_templates: declared
            .iter()
            .map(|(name, _)| ((*name).to_owned(), (*name).to_owned()))
            .collect(),
        recent_posts: Vec::new(),
        listing_terms: true,
        block_styles: Vec::new(),
        font_sizes: Vec::new(),
        colors: Vec::new(),
        templates: Vec::new(),
        asset_paths: BTreeSet::new(),
        stylesheets: Vec::new(),
    }
}

#[test]
fn a_shape_that_fails_to_render_fails_naming_the_template() {
    let theme = bare_theme("{{ no_such_function() }}");
    let findings = failing(&theme, Check::CanonicalShapesRender);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].template, "page-wide.html");
    assert_eq!(findings[0].subject, "page-wide: render");
    assert!(findings[0].rendered.is_none());
}

#[test]
fn a_declared_page_template_that_fails_to_render_fails_naming_it() {
    let ok = r#"{% extends "base.html" %}{% block main %}ok{% endblock %}"#;
    let theme = bare_theme_declaring(ok, &[("chapter", "{{ no_such_function() }}")]);
    let findings = failing(&theme, Check::CanonicalShapesRender);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].template, "page-chapter.html");
    assert_eq!(findings[0].subject, "chapter page template: render");
}

#[test]
fn a_declared_page_template_renders_a_body_of_h2_sections() {
    // Fails unless the body it is handed has at least three `<h2>` sections.
    let splits = r#"{% extends "base.html" %}{% block main %}{% set parts = body | split("<h2>") | list %}{% if parts | length < 4 %}{{ no_such_function() }}{% endif %}{% for p in parts %}<section>{{ p | safe }}</section>{% endfor %}{% endblock %}"#;
    let ok = r#"{% extends "base.html" %}{% block main %}ok{% endblock %}"#;
    let theme = bare_theme_declaring(ok, &[("projects", splits)]);
    let report = check_only(&theme, &[Check::CanonicalShapesRender]);
    assert!(report.passed(), "{report}");
}

#[test]
fn a_search_mount_in_a_declared_page_template_fails() {
    let ok = r#"{% extends "base.html" %}{% block main %}ok{% endblock %}"#;
    let mounts =
        r#"{% extends "base.html" %}{% block main %}<div id="fp-search"></div>{% endblock %}"#;
    let theme = bare_theme_declaring(ok, &[("chapter", mounts)]);
    let findings = failing(&theme, Check::SearchOmittedWithoutBackend);
    let subjects: Vec<&str> = findings.iter().map(|f| f.subject.as_str()).collect();
    assert_eq!(subjects, ["chapter page template"], "{findings:?}");
}

#[test]
fn an_unregistered_id_is_refused_not_checked_as_the_default() {
    let err = ThemeUnderCheck::from_registry(&ThemeRegistry::builtin(), "nope")
        .err()
        .expect("unknown id");
    assert!(matches!(err, ContractError::NotRegistered(ref id) if id == "nope"));
}

fn finding(check: Check, subject: &str) -> Finding {
    Finding {
        check,
        template: "home.html".to_owned(),
        subject: subject.to_owned(),
        message: format!("message for {subject}"),
        rendered: None,
    }
}

fn report(findings: Vec<Finding>) -> ContractReport {
    ContractReport {
        theme: "t".to_owned(),
        checks: Check::ALL.to_vec(),
        findings,
    }
}

fn status_of(results: &[CheckResult], check: Check) -> Status {
    results.iter().find(|r| r.check == check).unwrap().status
}

#[test]
fn without_a_base_every_finding_fails_its_check() {
    let draft = report(vec![finding(Check::PagerHooks, "page 1 data-fp-next")]);
    let results = draft.results(None);
    assert_eq!(results.len(), Check::ALL.len());
    assert_eq!(status_of(&results, Check::PagerHooks), Status::Fail);
    assert_eq!(status_of(&results, Check::TermChips), Status::Pass);
}

#[test]
fn a_finding_the_base_already_has_only_warns() {
    let base = report(vec![finding(Check::PagerHooks, "page 1 data-fp-next")]);
    let mut same = finding(Check::PagerHooks, "page 1 data-fp-next");
    same.message = "worded differently, rendered output differs".to_owned();
    let results = report(vec![same]).results(Some(&base));
    assert_eq!(status_of(&results, Check::PagerHooks), Status::Warn);
}

#[test]
fn a_new_finding_fails_even_when_its_check_already_failed_elsewhere() {
    let base = report(vec![finding(Check::PagerHooks, "page 1 data-fp-next")]);
    let draft = report(vec![
        finding(Check::PagerHooks, "page 1 data-fp-next"),
        finding(Check::PagerHooks, "page 1 data-fp-rows"),
    ]);
    let results = draft.results(Some(&base));
    let pager = results
        .iter()
        .find(|r| r.check == Check::PagerHooks)
        .unwrap();
    assert_eq!(pager.status, Status::Fail);
    let statuses: Vec<Status> = pager.findings.iter().map(|f| f.status).collect();
    assert_eq!(statuses, [Status::Warn, Status::Fail]);
}

/// Two different breaks in one render never share a comparison key, so a base with one of them
/// cannot turn the other, new one into a warning.
#[test]
fn different_breaks_of_one_page_are_compared_apart() {
    let base = report(vec![finding(Check::PagerHooks, "last page data-fp-pager")]);
    let draft = report(vec![
        finding(Check::PagerHooks, "last page data-fp-pager"),
        finding(Check::PagerHooks, "last page data-fp-next"),
    ]);
    assert_eq!(
        status_of(&draft.results(Some(&base)), Check::PagerHooks),
        Status::Fail
    );

    // A base whose archive failed to render does not excuse a draft that renders it but drops
    // the archive name.
    let base = report(vec![finding(Check::ArchiveIdentity, "archive: render")]);
    let draft = report(vec![finding(Check::ArchiveIdentity, "archive name")]);
    assert_eq!(
        status_of(&draft.results(Some(&base)), Check::ArchiveIdentity),
        Status::Fail
    );
}

/// Every finding a real theme can produce has its own subject: the same check, template and
/// subject never appear twice in one report.
#[test]
fn a_theme_broken_many_ways_reports_each_break_apart() {
    let theme = minimal_with(
        "home.html",
        r#"<nav class="pager" aria-label="Pagination" data-fp-pager>"#,
        r#"<nav class="pager" aria-label="Pagination"><span data-fp-next></span>"#,
    );
    let report = check(&theme);
    let pager: Vec<&str> = report
        .findings_of(Check::PagerHooks)
        .map(|f| f.subject.as_str())
        .collect();
    assert_eq!(
        pager,
        [
            "page 1 data-fp-pager",
            "last page data-fp-pager",
            "last page data-fp-next"
        ]
    );
    for (i, a) in report.findings.iter().enumerate() {
        for b in &report.findings[i + 1..] {
            assert!(!a.same_place(b), "{a} and {b} share a comparison key");
        }
    }
}

/// An archive listing missing both pager hooks reports each hook on its own.
#[test]
fn an_archive_missing_both_pager_hooks_reports_each() {
    let theme = minimal_with_edits(
        "home.html",
        &[(" data-fp-pager>", ">"), (" data-fp-next>", ">")],
    );
    let report = check_only(&theme, &[Check::ArchiveIdentity]);
    let subjects: Vec<&str> = report.findings.iter().map(|f| f.subject.as_str()).collect();
    assert_eq!(subjects, ["archive data-fp-pager", "archive data-fp-next"]);
}

#[test]
fn a_fixed_finding_passes() {
    let base = report(vec![finding(Check::TermChips, "listing row")]);
    let results = report(Vec::new()).results(Some(&base));
    assert!(results.iter().all(|r| r.status == Status::Pass));
}

/// The serialized shape P1's validation results (HTTP, MCP) build on.
#[test]
fn results_serialize_with_stable_names() {
    let base = report(Vec::new());
    let draft = report(vec![finding(Check::PagerHooks, "page 1 data-fp-next")]);
    let results = draft.results(Some(&base));
    let pager = serde_json::to_value(&results[2]).unwrap();
    assert_eq!(
        pager,
        serde_json::json!({
            "check": "pager-hooks",
            "status": "fail",
            "findings": [{
                "status": "fail",
                "check": "pager-hooks",
                "template": "home.html",
                "subject": "page 1 data-fp-next",
                "message": "message for page 1 data-fp-next",
            }],
        })
    );
    for check in Check::ALL {
        assert_eq!(serde_json::to_value(check).unwrap(), check.key());
    }
}

#[test]
fn the_example_theme_shows_and_styles_layouts() {
    let report = check_only(&minimal(), &[Check::LayoutBlocks]);
    assert!(report.passed(), "{report}");
}

#[test]
fn a_stylesheet_missing_a_layout_hook_fails_naming_it() {
    let theme = minimal_with(
        "assets/css/site.css",
        ".fp-spacer { height: var(--fp-spacer-height, 2rem); }",
        ".fp-spacer { height: 2rem; }",
    );
    let findings = failing(&theme, Check::LayoutBlocks);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].template, "stylesheets");
    assert!(
        findings[0]
            .message
            .starts_with("no stylesheet uses --fp-spacer-height;"),
        "{}",
        findings[0].message
    );
}

#[test]
fn a_hook_only_in_a_comment_does_not_count() {
    let theme = minimal_with(
        "assets/css/site.css",
        ".fp-spacer { height: var(--fp-spacer-height, 2rem); }",
        "/* .fp-spacer { height: var(--fp-spacer-height, 2rem); } */",
    );
    let findings = failing(&theme, Check::LayoutBlocks);
    assert!(
        findings[0].message.contains("--fp-spacer-height"),
        "{}",
        findings[0].message
    );
}

#[test]
fn an_escaped_body_fails_the_layout_check_on_each_page_shape() {
    let theme = minimal_with_edits("single.html", &[("{{ body | safe }}", "{{ body }}")]);
    let findings = failing(&theme, Check::LayoutBlocks);
    let subjects: Vec<&str> = findings.iter().map(|f| f.subject.as_str()).collect();
    assert!(subjects.contains(&"single"), "{findings:?}");
}

#[test]
fn the_builtin_theme_shows_and_styles_layouts() {
    let theme = ThemeUnderCheck::from_registry(&ThemeRegistry::builtin(), DEFAULT_THEME)
        .expect("the built-in theme");
    let report = check_only(&theme, &[Check::LayoutBlocks]);
    assert!(report.passed(), "{report}");
}

#[test]
fn the_example_theme_draws_each_block_style_it_declares() {
    let theme = minimal();
    let names: Vec<&str> = theme.block_styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["card", "outline"]);
    let report = check_only(&theme, &[Check::BlockStyles]);
    assert!(report.passed(), "{report}");
}

#[test]
fn a_declared_block_style_no_rule_names_fails_naming_it() {
    let theme = minimal_with_edits(
        "assets/css/site.css",
        &[
            (
                ".body .fp-style-outline .fp-button {",
                ".body .outline .fp-button {",
            ),
            // A class that only starts with the style's isn't its rule.
            (
                ".fp-layout.fp-style-card {",
                ".fp-layout.fp-style-outlined {",
            ),
        ],
    );
    let findings = failing(&theme, Check::BlockStyles);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "outline");
    assert!(
        findings[0]
            .message
            .contains("no stylesheet has a rule for .fp-style-outline;"),
        "{}",
        findings[0].message
    );
}

#[test]
fn a_theme_that_declares_no_block_styles_passes() {
    let theme = ThemeUnderCheck::from_registry(&ThemeRegistry::builtin(), DEFAULT_THEME)
        .expect("the built-in theme");
    assert!(check_only(&theme, &[Check::BlockStyles]).passed());
}

#[test]
fn the_example_theme_draws_each_font_size_it_declares() {
    let theme = minimal();
    let names: Vec<&str> = theme.font_sizes.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["small", "medium", "large", "x-large"]);
    let report = check_only(&theme, &[Check::FontSizes]);
    assert!(report.passed(), "{report}");
}

#[test]
fn a_declared_font_size_no_rule_names_fails_naming_it() {
    // `.fp-size-larger` isn't the rule for `large`.
    let theme = minimal_with("assets/css/site.css", ".fp-size-large ", ".fp-size-larger ");
    let findings = failing(&theme, Check::FontSizes);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "large");
    assert!(
        findings[0]
            .message
            .contains("no stylesheet has a rule for .fp-size-large;"),
        "{}",
        findings[0].message
    );
}

#[test]
fn a_theme_that_declares_no_font_sizes_passes() {
    let theme = ThemeUnderCheck::from_registry(&ThemeRegistry::builtin(), DEFAULT_THEME)
        .expect("the built-in theme");
    assert!(theme.font_sizes.is_empty());
    assert!(check_only(&theme, &[Check::FontSizes]).passed());
}
