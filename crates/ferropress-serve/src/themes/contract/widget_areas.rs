//! [`Check::WidgetAreasRender`]: every widget area the theme declares shows a widget on some
//! page that can show it.
//!
//! Core hands `widgets` to every page it renders through the theme, so an area works on the
//! site wherever a template draws it: on posts and pages (`single.html`, `page-wide.html` and
//! each page template the manifest declares), on the front page and archives (`home.html`), on
//! the not-found page (`404.html`) and on a form's result page (`form.html`), the last two only
//! when the theme ships them. A probe widget is placed in one area alone and each of those
//! templates is rendered with the context it really gets; the area passes when any of them
//! surfaces the widget's title and its body unescaped (`| safe`: core hands the theme sanitized
//! HTML). Nothing is assumed about the theme's wrapper markup; a theme that declares no areas
//! has nothing to check. A template the manifest does not declare is never rendered by core,
//! so an area drawn only there fails.

use serde_json::{Value, json};

use super::checks::Findings;
use super::{Check, Finding, ThemeUnderCheck, probes};
use crate::content::FormResultStatus;
use crate::page_templates::file_of;
use crate::templates::{
    FORM_RESULT_TEMPLATE, HOME_TEMPLATE, NOT_FOUND_TEMPLATE, PAGE_WIDE_TEMPLATE, SINGLE_TEMPLATE,
};
use crate::themes::not_found_sample_context;
use crate::themes::samples::SECTIONED_BODY;

const PROBE_TITLE: &str = "Contract-Probe-Widget-Title-w4r7z2";
const PROBE_HOOK: &str = r#"data-fp-widget="contract-probe-w4r7z2""#;

/// Where an area no page shows is reported: the manifest that declares it. The templates tried
/// depend on what else the theme ships (its page templates, `404.html`, `form.html`), so they
/// are named in the message only; were they the finding's `template`, the gate would take an
/// area the live theme already fails for a new failure whenever a draft added a page template,
/// and refuse the draft for it.
const AREA_FINDING_FILE: &str = "theme.toml";

/// One page that can show a widget area: the template, what the finding calls it, and the
/// probe context core's render of it gets (before the probe widget is placed).
struct Shape {
    template: String,
    label: String,
    ctx: Value,
}

impl Shape {
    fn new(template: impl Into<String>, label: impl Into<String>, ctx: Value) -> Self {
        Self {
            template: template.into(),
            label: label.into(),
            ctx,
        }
    }
}

/// Every page shape of `theme` that core renders with `widgets`, in the order a finding names
/// them.
fn shapes(theme: &ThemeUnderCheck) -> Vec<Shape> {
    let mut shapes = vec![
        Shape::new(SINGLE_TEMPLATE, SINGLE_TEMPLATE, probes::single()),
        Shape::new(
            HOME_TEMPLATE,
            HOME_TEMPLATE,
            probes::home_bare(Vec::new(), 0),
        ),
        Shape::new(
            HOME_TEMPLATE,
            format!("{HOME_TEMPLATE} (archive)"),
            probes::archive("Sample Term", None, vec![probes::row()], 1, Value::Null),
        ),
        Shape::new(
            PAGE_WIDE_TEMPLATE,
            PAGE_WIDE_TEMPLATE,
            probes::page_with_sections(SECTIONED_BODY),
        ),
    ];
    for (name, _) in &theme.page_templates {
        let file = file_of(name);
        shapes.push(Shape::new(
            file.clone(),
            file,
            super::recent_posts::page_probe(theme, name),
        ));
    }
    if theme.engine.has_template(NOT_FOUND_TEMPLATE) {
        shapes.push(Shape::new(
            NOT_FOUND_TEMPLATE,
            NOT_FOUND_TEMPLATE,
            not_found_sample_context(),
        ));
    }
    if theme.engine.has_template(FORM_RESULT_TEMPLATE) {
        shapes.push(Shape::new(
            FORM_RESULT_TEMPLATE,
            FORM_RESULT_TEMPLATE,
            super::form_result::probe(FormResultStatus::Invalid),
        ));
    }
    shapes
}

pub(super) fn widget_areas_render(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::WidgetAreasRender);
    let shapes = shapes(theme);
    let tried: Vec<&str> = shapes.iter().map(|s| s.label.as_str()).collect();
    for (area, _) in &theme.widget_areas {
        let subject = format!("area {area}");
        let widgets = json!({ area.as_str(): [{
            "id": 1, "kind": "text", "title": PROBE_TITLE,
            "html": format!("<div {PROBE_HOOK}><p>probe</p></div>"),
        }]});
        // Render every page before looking for the area, so a page that fails to render is
        // reported even when another one shows the area.
        let pages: Vec<Option<String>> = shapes
            .iter()
            .map(|shape| {
                let mut ctx = shape.ctx.clone();
                ctx["widgets"] = widgets.clone();
                f.render(&shape.template, &subject, &ctx)
            })
            .collect();
        let Some(pages) = pages.into_iter().collect::<Option<Vec<String>>>() else {
            continue;
        };
        if !pages
            .iter()
            .any(|html| html.contains(PROBE_TITLE) && html.contains(PROBE_HOOK))
        {
            f.push(
                AREA_FINDING_FILE,
                &subject,
                format!(
                    "the declared `{area}` widget area must render its widgets' title and \
                     unescaped body on some page that can show it; tried {}",
                    tried.join(", ")
                ),
                None,
            );
        }
    }
    f.into_vec()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::tests::{copy_dir, example_theme_dir, failing};
    use super::*;
    use crate::themes::ThemeRegistry;

    /// A copy of the example theme with extra `[widget_areas]` and `[page_templates]` entries
    /// in its manifest and `files` written (each `(path, source)`, new or replacing), loaded
    /// through the registry as production loads it.
    fn example_with(areas: &str, page_templates: &str, files: &[(&str, &str)]) -> ThemeUnderCheck {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("minimal");
        copy_dir(&example_theme_dir(), &dest);
        let manifest = dest.join("theme.toml");
        let mut toml = std::fs::read_to_string(&manifest).unwrap();
        let header = "[widget_areas]\nsidebar = \"Sidebar\"\n";
        assert!(toml.contains(header));
        toml = toml.replace(header, &format!("{header}{areas}"));
        if !page_templates.is_empty() {
            toml.push_str(&format!("\n[page_templates]\n{page_templates}"));
        }
        std::fs::write(&manifest, toml).unwrap();
        for (path, source) in files {
            std::fs::write(dest.join(path), source).unwrap();
        }
        let registry = ThemeRegistry::load_dir(tmp.path());
        ThemeUnderCheck::from_registry(&registry, "minimal").expect("the edited theme loads")
    }

    /// A page template that draws `area` and nothing else of the theme's chrome.
    fn page_drawing(area: &str) -> String {
        format!(
            r#"{{% extends "base.html" %}}{{% block main %}}{{{{ body | safe }}}}{{% for w in widgets["{area}"] %}}<h2>{{{{ w.title }}}}</h2>{{{{ w.html | safe }}}}{{% endfor %}}{{% endblock %}}"#
        )
    }

    /// The example theme's `404.html`, also drawing `area`.
    fn not_found_drawing(area: &str) -> String {
        let source = std::fs::read_to_string(example_theme_dir().join("404.html")).unwrap();
        let end = "{% endblock %}";
        assert!(source.contains(end));
        source.replacen(
            end,
            &format!(
                r#"{{% for w in widgets["{area}"] %}}<h2>{{{{ w.title }}}}</h2>{{{{ w.html | safe }}}}{{% endfor %}}{end}"#
            ),
            1,
        )
    }

    fn passes(theme: &ThemeUnderCheck) {
        let report = super::super::check_only(theme, &[Check::WidgetAreasRender]);
        assert!(report.passed(), "{:#?}", report.findings);
    }

    #[test]
    fn an_area_drawn_only_by_404_passes() {
        let theme = example_with(
            "not-found = \"404 links\"\n",
            "",
            &[("404.html", &not_found_drawing("not-found"))],
        );
        passes(&theme);
    }

    #[test]
    fn an_area_drawn_only_by_a_declared_page_template_passes() {
        let theme = example_with(
            "promo = \"Promo column\"\n",
            "landing = \"Landing\"\n",
            &[("page-landing.html", &page_drawing("promo"))],
        );
        passes(&theme);
    }

    /// The page an opted-in template renders with has its `recent_posts`, as the server's
    /// does, so a template that needs the list (`length` refuses an undefined value) can draw
    /// an area.
    #[test]
    fn an_area_drawn_by_a_template_listing_recent_posts_passes() {
        let drawing = page_drawing("promo").replace(
            "{% block main %}",
            "{% block main %}{% if recent_posts | length > 1 %}<h3>More</h3>{% endif %}",
        );
        let theme = example_with(
            "promo = \"Promo\"\n",
            "landing = { label = \"Landing\", recent_posts = 2 }\n",
            &[("page-landing.html", &drawing)],
        );
        passes(&theme);
    }

    #[test]
    fn an_area_drawn_nowhere_fails_naming_every_template_tried() {
        let theme = example_with(
            "nowhere = \"Nowhere\"\n",
            "landing = \"Landing\"\n",
            &[("page-landing.html", &page_drawing("promo"))],
        );
        let findings = failing(&theme, Check::WidgetAreasRender);
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].subject, "area nowhere");
        assert_eq!(findings[0].template, "theme.toml");
        assert!(
            findings[0].message.ends_with(
                "tried single.html, home.html, home.html (archive), page-wide.html, \
                 page-landing.html, page-showcase.html, 404.html, form.html"
            ),
            "{}",
            findings[0].message
        );
    }

    /// The theme loader refuses a `page-<name>.html` the manifest doesn't declare, so the file
    /// is added to the engine directly: core never renders it, and neither does the check.
    #[test]
    fn an_area_drawn_only_by_an_undeclared_page_template_fails() {
        let mut theme = example_with("promo = \"Promo column\"\n", "", &[]);
        theme
            .engine
            .add_template("page-landing.html".to_owned(), page_drawing("promo"))
            .unwrap();
        let findings = failing(&theme, Check::WidgetAreasRender);
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].subject, "area promo");
        assert!(
            !findings[0].message.contains("page-landing.html"),
            "{}",
            findings[0].message
        );
    }

    #[test]
    fn an_area_drawn_only_on_archives_passes() {
        let home = std::fs::read_to_string(example_theme_dir().join("home.html")).unwrap();
        let end = "{% endblock %}";
        assert!(home.contains(end));
        let home = home.replacen(
            end,
            r#"{% if archive %}{% for w in widgets["archive-side"] %}<h2>{{ w.title }}</h2>{{ w.html | safe }}{% endfor %}{% endif %}{% endblock %}"#,
            1,
        );
        let theme = example_with(
            "archive-side = \"Archive sidebar\"\n",
            "",
            &[("home.html", &home)],
        );
        passes(&theme);
    }

    /// A template that does not render is a finding of this check even when another page shows
    /// the area, so the break is never hidden behind a pass.
    #[test]
    fn a_page_template_that_fails_to_render_is_reported_though_the_area_shows_elsewhere() {
        let mut theme = example_with("", "", &[]);
        theme
            .engine
            .add_template(
                "page-broken.html".to_owned(),
                "{{ missing_fn() }}".to_owned(),
            )
            .unwrap();
        theme
            .page_templates
            .push(("broken".to_owned(), "Broken".to_owned()));
        let findings = failing(&theme, Check::WidgetAreasRender);
        let subjects: BTreeSet<_> = findings.iter().map(|f| f.subject.as_str()).collect();
        assert_eq!(subjects, BTreeSet::from(["area sidebar: render"]));
        assert_eq!(findings[0].template, "page-broken.html");
    }
}
