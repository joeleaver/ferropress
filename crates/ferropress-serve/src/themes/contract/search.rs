//! [`Check::Search`]: a theme's search reaches core's results page, and its `search.html`, when
//! shipped, shows the search (`docs/design/keyword-search.md`).
//!
//! - On every page shape rendered with `features.search` true, every form with a control named
//!   `s` sends it to the results page: to `/` (as a relative or same-site URL), by GET. A box
//!   that posts, or sends `s` anywhere else, finds nothing.
//! - A shipped `search.html` renders a page of results, a search with none and a page with no
//!   words, and shows the words searched for and each result's title and link.
//! - A results page that reads a result's byline or terms shows them right: a page that
//!   renders differently once the probe result's `author` is taken away must show the name,
//!   and once its `author_url` is taken away must link the name there; one that renders
//!   differently once its `terms` are taken away must link at least one chip's name to its
//!   `href`. A theme that reads neither (as every theme written before results carried them)
//!   is held to nothing more.
//!
//! How the box or the page looks, and anything about its copy, is the theme's own business.

use scraper::{ElementRef, Html, Selector};
use serde_json::{Value, json};
use url::Url;

use super::checks::{Findings, Shape, chrome_shapes};
use super::{Check, Finding, ThemeUnderCheck};
use crate::templates::SEARCH_TEMPLATE;
use crate::themes::{
    SEARCH_SAMPLE_AUTHOR, SEARCH_SAMPLE_QUERY, SEARCH_SAMPLE_RESULTS, SEARCH_SAMPLE_TERMS,
    search_sample_context,
};

/// Two pages at different depths of the probe site (`site.url`). A form's `action` must lead to
/// the site root from both, so a relative `../` that happens to reach `/` from one depth does
/// not pass.
const BASES: [&str; 2] = ["https://example.com/probe", "https://example.com/a/b/probe"];

pub(super) fn search(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::Search);
    let features = json!({"search": true, "semantic_search": false});
    for Shape {
        template,
        subject,
        ctx,
    } in chrome_shapes(theme, &features)
    {
        if let Some(html) = f.render(&template, &subject, &ctx) {
            for (n, problem) in search_form_problems(&html) {
                f.push(
                    &template,
                    &format!("{subject}: search form {n}"),
                    problem,
                    Some(&html),
                );
            }
        }
    }
    if theme.engine.has_template(SEARCH_TEMPLATE) {
        results_page(&mut f);
    }
    f.into_vec()
}

/// `search.html` shows the search on a page of results, and renders with no results and with
/// no words.
fn results_page(f: &mut Findings<'_>) {
    if let Some(html) = f.render(SEARCH_TEMPLATE, "results", &search_sample_context()) {
        let page = Shown::of(&html);
        if !page.shows(SEARCH_SAMPLE_QUERY) {
            f.push(
                SEARCH_TEMPLATE,
                "results: query",
                "must show the words searched for (`search.query`, or `title`)".to_owned(),
                Some(&html),
            );
        }
        for (title, url) in SEARCH_SAMPLE_RESULTS {
            if !page.links(url, title) {
                f.push(
                    SEARCH_TEMPLATE,
                    &format!("results: {url}"),
                    "must show each result's `title`, linked to its `url`".to_owned(),
                    Some(&html),
                );
            }
        }
        result_fields(f, &html, &page);
    }
    let mut none = search_sample_context();
    none["search"]["total"] = json!(0);
    none["search"]["results"] = json!([]);
    none["search"]["pager"] = Value::Null;
    if let Some(html) = f.render(SEARCH_TEMPLATE, "no results", &none)
        && !Shown::of(&html).shows(SEARCH_SAMPLE_QUERY)
    {
        f.push(
            SEARCH_TEMPLATE,
            "no results: query",
            "must show the words searched for when nothing matches".to_owned(),
            Some(&html),
        );
    }
    let mut empty = none;
    empty["search"]["query"] = json!("");
    empty["title"] = json!("Search");
    f.render(SEARCH_TEMPLATE, "no words", &empty);
}

/// The probe result's byline and terms, checked only when the page reads them: when taking a
/// field away from the first result changes the render (see the module docs).
fn result_fields(f: &mut Findings<'_>, html: &str, page: &Shown) {
    let (author, author_url) = SEARCH_SAMPLE_AUTHOR;
    let mut without = |subject: &str, field: &str, value: Value| {
        let mut ctx = search_sample_context();
        ctx["search"]["results"][0][field] = value;
        f.render(SEARCH_TEMPLATE, subject, &ctx)
            .map(|other| other != html)
    };
    let reads_author = without("results without an author", "author", Value::Null);
    let reads_author_url = without("results without an author link", "author_url", Value::Null);
    let reads_terms = without("results without terms", "terms", json!([]));
    if reads_author == Some(true) && !page.shows(author) {
        f.push(
            SEARCH_TEMPLATE,
            "results: author",
            format!("reads a result's `author`, so must show it (the probe's is {author:?})"),
            Some(html),
        );
    }
    if reads_author_url == Some(true) && !page.links(author_url, author) {
        f.push(
            SEARCH_TEMPLATE,
            "results: author_url",
            format!(
                "reads a result's `author_url`, so must link the `author` there (the probe's                  {author:?} at {author_url:?})"
            ),
            Some(html),
        );
    }
    if reads_terms == Some(true)
        && !SEARCH_SAMPLE_TERMS
            .iter()
            .any(|&(name, href, _, _)| page.links(href, name))
    {
        f.push(
            SEARCH_TEMPLATE,
            "results: terms",
            "reads a result's `terms`, so must show at least one chip's `name`, linked to its              `href`"
                .to_owned(),
            Some(html),
        );
    }
}

/// What a rendered page shows a visitor, its entities decoded: its text, the values its
/// inputs hold, and its links.
struct Shown {
    text: String,
    values: Vec<String>,
    links: Vec<(String, String)>,
}

impl Shown {
    fn of(html: &str) -> Self {
        let doc = Html::parse_document(html);
        let body = Selector::parse("body").expect("a valid selector");
        let inputs = Selector::parse("input[value]").expect("a valid selector");
        let anchors = Selector::parse("a[href]").expect("a valid selector");
        let text_of = |el: ElementRef<'_>| el.text().collect::<String>();
        Self {
            text: doc.select(&body).map(text_of).collect(),
            values: doc
                .select(&inputs)
                .filter_map(|el| el.value().attr("value").map(str::to_owned))
                .collect(),
            links: doc
                .select(&anchors)
                .map(|a| {
                    (
                        a.value().attr("href").unwrap_or_default().to_owned(),
                        text_of(a),
                    )
                })
                .collect(),
        }
    }

    /// Whether `words` are in the page's text or in a box's value.
    fn shows(&self, words: &str) -> bool {
        self.text.contains(words) || self.values.iter().any(|v| v == words)
    }

    /// Whether some link to `url` reads `title`.
    fn links(&self, url: &str, title: &str) -> bool {
        self.links
            .iter()
            .any(|(href, text)| href == url && text.contains(title))
    }
}

/// What is wrong with each form in `html` that sends `s`, numbered from 1 among those forms.
fn search_form_problems(html: &str) -> Vec<(usize, String)> {
    let doc = Html::parse_document(html);
    let forms = Selector::parse("form").expect("a valid selector");
    let named_s = Selector::parse(r#"[name="s"]"#).expect("a valid selector");
    let submitters =
        Selector::parse("button, input[type=submit], input[type=image]").expect("a valid selector");
    let mut problems = Vec::new();
    let search_forms = doc
        .select(&forms)
        .filter(|form| form.select(&named_s).next().is_some());
    for (n, form) in (1..).zip(search_forms) {
        let mut wrong = Vec::new();
        if let Some(problem) = action_problem(form.value().attr("action"), "action") {
            wrong.push(problem);
        }
        if let Some(problem) = method_problem(form.value().attr("method"), "method") {
            wrong.push(problem);
        }
        for submitter in form.select(&submitters).filter(is_submit_control) {
            let el = submitter.value();
            if let Some(action) = el.attr("formaction")
                && let Some(problem) = action_problem(Some(action), "a button's formaction")
            {
                wrong.push(problem);
            }
            if let Some(method) = el.attr("formmethod")
                && let Some(problem) = method_problem(Some(method), "a button's formmethod")
            {
                wrong.push(problem);
            }
        }
        if !wrong.is_empty() {
            problems.push((
                n,
                format!(
                    "a form with a field named `s` must send it to the results page \
                     (`action=\"/\"`, `method=\"get\"`): {}",
                    wrong.join("; ")
                ),
            ));
        }
    }
    problems
}

/// A `<button>` submits unless its type says otherwise; the selector already chose the inputs
/// that submit.
fn is_submit_control(el: &ElementRef<'_>) -> bool {
    let el = el.value();
    el.name() != "button"
        || el
            .attr("type")
            .is_none_or(|t| t.trim().eq_ignore_ascii_case("submit"))
}

/// Why `action` (the attribute `what`) does not lead to the site root, or `None` when it does
/// from every probe depth. A missing or empty action sends the form to the page it is on.
fn action_problem(action: Option<&str>, what: &str) -> Option<String> {
    let Some(action) = action.map(str::trim).filter(|a| !a.is_empty()) else {
        return Some(format!(
            "{what} is missing, so the form goes to the page it is on"
        ));
    };
    let reaches_root = BASES.iter().all(|base| {
        let base = Url::parse(base).expect("a valid base");
        base.join(action).is_ok_and(|to| {
            to.origin() == base.origin()
                && to.path() == "/"
                && to.query().is_none_or(str::is_empty)
                && to.fragment().is_none()
        })
    });
    (!reaches_root).then(|| format!("{what} {action:?} does not lead to `/` on this site"))
}

/// Why `method` (the attribute `what`) is not GET, or `None` when it is (or is absent).
fn method_problem(method: Option<&str>, what: &str) -> Option<String> {
    let method = method?.trim();
    (!method.is_empty() && !method.eq_ignore_ascii_case("get"))
        .then(|| format!("{what} is {method:?}, not GET"))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{failing, minimal_with, minimal_with_files};
    use super::*;

    fn problems(html: &str) -> Vec<usize> {
        search_form_problems(html)
            .into_iter()
            .map(|(n, _)| n)
            .collect()
    }

    #[test]
    fn a_get_form_to_the_root_passes() {
        for form in [
            r#"<form action="/" method="get"><input name="s"></form>"#,
            r#"<form action="/"><input name="s"></form>"#,
            r#"<form action="https://example.com/" method="GET"><input name="s"></form>"#,
            r#"<form action="//example.com/"><input name="s"><button>Go</button></form>"#,
            // A form without `s` is not a search box.
            r#"<form method="post" action="/_fp/forms/x"><input name="email"></form>"#,
        ] {
            assert!(problems(form).is_empty(), "{form}");
        }
    }

    #[test]
    fn a_search_form_elsewhere_or_posting_fails() {
        for form in [
            r#"<form method="get"><input name="s"></form>"#,
            r#"<form action="/search"><input name="s"></form>"#,
            r#"<form action="/?s="><input name="s"></form>"#,
            r#"<form action="https://elsewhere.example/"><input name="s"></form>"#,
            r#"<form action="../"><input name="s"></form>"#,
            r#"<form action="/" method="post"><input name="s"></form>"#,
            r#"<form action="/"><input name="s"><button formmethod="post">Go</button></form>"#,
            r#"<form action="/"><input name="s"><input type="submit" formaction="/find"></form>"#,
        ] {
            assert_eq!(problems(form), [1], "{form}");
        }
        // A button that does not submit can say what it likes.
        let reset = r#"<form action="/"><input name="s"><button type="button" formmethod="post">x</button></form>"#;
        assert!(problems(reset).is_empty());
    }

    #[test]
    fn a_misdirected_search_box_in_the_chrome_fails_on_every_shape() {
        let theme = minimal_with(
            "base.html",
            "<body>",
            r#"<body><form action="/search"><input name="s"></form>"#,
        );
        let findings = failing(&theme, Check::Search);
        assert!(
            findings
                .iter()
                .any(|f| f.subject == "single: search form 1"),
            "{findings:#?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f.subject == "search results: search form 1"),
            "{findings:#?}"
        );
    }

    /// The subjects `search.html` fails `search` on, once `from` is replaced with `to` in it.
    fn results_failures(from: &str, to: &str) -> Vec<String> {
        failing(&minimal_with("search.html", from, to), Check::Search)
            .into_iter()
            .map(|f| f.subject)
            .collect()
    }

    /// The example theme's line that shows a result's byline.
    const BYLINE: &str =
        r#"<a href="{{ result.author_url }}" rel="author">{{ result.author }}</a>"#;
    /// The example theme's line that shows a result's terms.
    const CHIPS: &str = r#"<a href="{{ term.href }}" class="term">{{ term.name }}</a>"#;

    #[test]
    fn a_results_page_showing_the_byline_and_terms_right_passes() {
        let theme = minimal_with("search.html", "", "");
        let report = super::super::check_only(&theme, &[Check::Search]);
        assert!(report.passed(), "{report}");
    }

    #[test]
    fn a_results_page_reading_no_byline_or_terms_is_not_held_to_them() {
        // A results page written before results carried them, as 0.15.0's example theme's.
        let theme = minimal_with_files(&[
            (
                "search.html",
                "{% if result.dateline or result.author %}",
                "{% if false %}",
            ),
            ("search.html", "{% if result.terms %}", "{% if false %}"),
        ]);
        let report = super::super::check_only(&theme, &[Check::Search]);
        assert!(report.passed(), "{report}");
    }

    #[test]
    fn a_results_page_misshowing_the_byline_or_terms_fails() {
        // The name is read but never shown.
        let hidden = r#"<a href="{{ result.author_url }}" rel="author" data-who="{{ result.author }}">x</a>"#;
        assert_eq!(
            results_failures(BYLINE, hidden),
            ["results: author", "results: author_url"]
        );
        // The name is shown, linked somewhere else.
        let elsewhere = r#"<a href="/people" rel="author">{{ result.author }}</a>{{ result.author_url | length }}"#;
        assert_eq!(results_failures(BYLINE, elsewhere), ["results: author_url"]);
        // The chips are read, but not linked.
        let unlinked = r#"<span class="term">{{ term.name }}</span>"#;
        assert_eq!(results_failures(CHIPS, unlinked), ["results: terms"]);
    }

    #[test]
    fn a_results_page_that_drops_the_query_or_the_links_fails() {
        let theme = minimal_with("search.html", "{{ result.url }}", "/elsewhere");
        let subjects: Vec<String> = failing(&theme, Check::Search)
            .into_iter()
            .map(|f| f.subject)
            .collect();
        assert_eq!(
            subjects,
            [
                "results: /sample-search-result",
                "results: /second-sample-result"
            ]
        );
    }
}
