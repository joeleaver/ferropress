//! The render-based contract checks: each renders the theme against probe contexts
//! ([`super::probes`]) and looks for structural evidence, never for the theme's own copy or
//! class names. A render error is itself a finding of the check that needed the render.

use serde_json::{Value, json};

use super::probes;
use super::{Check, Finding, ThemeUnderCheck};
use crate::page_templates::file_of;
use crate::templates::{
    FORM_RESULT_TEMPLATE, HOME_TEMPLATE, NOT_FOUND_TEMPLATE, PAGE_WIDE_TEMPLATE, SINGLE_TEMPLATE,
};
use crate::themes::not_found_sample_context;
use crate::themes::samples::SECTIONED_BODY;

/// The three endless-scroll hook attributes, as a real (boolean) markup attribute writes them.
/// The trailing `>` tells the attribute apart from a script's own `[data-fp-rows]`-style
/// selector strings: a bare `contains("data-fp-rows")` would pass with no markup at all.
const ROWS_HOOK: &str = "data-fp-rows>";
const PAGER_HOOK: &str = "data-fp-pager>";
const NEXT_HOOK: &str = "data-fp-next>";

/// Collects one check's findings.
pub(super) struct Findings<'a> {
    theme: &'a ThemeUnderCheck,
    check: Check,
    found: Vec<Finding>,
}

impl<'a> Findings<'a> {
    pub(super) fn new(theme: &'a ThemeUnderCheck, check: Check) -> Self {
        Self {
            theme,
            check,
            found: Vec::new(),
        }
    }

    /// Record a finding; `rendered` is the output that showed it, when there is one.
    pub(super) fn push(
        &mut self,
        template: &str,
        subject: &str,
        message: String,
        rendered: Option<&str>,
    ) {
        self.found.push(Finding {
            check: self.check,
            template: template.to_owned(),
            subject: subject.to_owned(),
            message,
            rendered: rendered.map(str::to_owned),
        });
    }

    /// Render `template` with `ctx`; a render error is recorded as a finding whose subject is
    /// `"<subject>: render"` (distinct from what the caller then checks in the output) and
    /// gives `None`.
    pub(super) fn render(&mut self, template: &str, subject: &str, ctx: &Value) -> Option<String> {
        match self.theme.engine.render(template, ctx) {
            Ok(html) => Some(html),
            Err(e) => {
                self.push(
                    template,
                    &format!("{subject}: render"),
                    format!("must render ({subject}): {e}"),
                    None,
                );
                None
            }
        }
    }

    pub(super) fn into_vec(self) -> Vec<Finding> {
        self.found
    }
}

/// [`Check::WidgetAreasRender`]: a probe widget placed in a declared area alone has its title
/// and its body surfaced on a single page or the front page (a theme may give an area to only
/// some page kinds), the body unescaped (`| safe`: core hands the theme sanitized HTML).
/// Nothing is assumed about the theme's wrapper markup; a theme that declares no areas has
/// nothing to check.
pub(super) fn widget_areas_render(theme: &ThemeUnderCheck) -> Vec<Finding> {
    const PROBE_TITLE: &str = "Contract-Probe-Widget-Title-w4r7z2";
    const PROBE_HOOK: &str = r#"data-fp-widget="contract-probe-w4r7z2""#;

    let mut f = Findings::new(theme, Check::WidgetAreasRender);
    for (area, _) in &theme.widget_areas {
        let subject = format!("area {area}");
        let widgets = json!({ area.as_str(): [{
            "id": 1, "kind": "text", "title": PROBE_TITLE,
            "html": format!("<div {PROBE_HOOK}><p>probe</p></div>"),
        }]});
        let mut single = probes::single();
        single["widgets"] = widgets.clone();
        let mut home = probes::home_bare(Vec::new(), 0);
        home["widgets"] = widgets;
        // Render every page before looking for the area, so a page that fails to render is
        // reported even when another one shows the area.
        let pages: Vec<Option<String>> = [(SINGLE_TEMPLATE, &single), (HOME_TEMPLATE, &home)]
            .into_iter()
            .map(|(template, ctx)| f.render(template, &subject, ctx))
            .collect();
        let Some(pages) = pages.into_iter().collect::<Option<Vec<String>>>() else {
            continue;
        };
        if !pages
            .iter()
            .any(|html| html.contains(PROBE_TITLE) && html.contains(PROBE_HOOK))
        {
            f.push(
                &format!("{SINGLE_TEMPLATE}, {HOME_TEMPLATE}"),
                &subject,
                format!(
                    "the declared `{area}` widget area must render its widgets' title and \
                     unescaped body on a single or home page"
                ),
                None,
            );
        }
    }
    f.into_vec()
}

/// [`Check::PagerHooks`]: the front page's pager carries `data-fp-rows` / `data-fp-pager` /
/// `data-fp-next` on a page with an older link, and the last page (no older link) carries no
/// `data-fp-next`, so the "spent" branch is checked too.
pub(super) fn pager_hooks(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::PagerHooks);
    let mut page1 = probes::base_ctx();
    page1["is_home"] = json!(true);
    page1["archive"] = Value::Null;
    probes::set_rows(&mut page1, vec![probes::row()], 20);
    page1["pager"] = probes::first_of_two_pager();
    if let Some(html) = f.render(HOME_TEMPLATE, "page 1", &page1) {
        for hook in [ROWS_HOOK, PAGER_HOOK, NEXT_HOOK] {
            if !html.contains(hook) {
                f.push(
                    HOME_TEMPLATE,
                    &format!("page 1 {}", hook.trim_end_matches('>')),
                    format!("page 1 must carry {hook:?}"),
                    Some(&html),
                );
            }
        }
    }

    let mut last = page1;
    last["pager"] = json!({"older": null, "newer": "/", "page": 2, "total_pages": 2});
    if let Some(html) = f.render(HOME_TEMPLATE, "last page", &last) {
        if !html.contains(PAGER_HOOK) {
            f.push(
                HOME_TEMPLATE,
                "last page data-fp-pager",
                format!("the last page must carry {PAGER_HOOK:?}"),
                Some(&html),
            );
        }
        if html.contains(NEXT_HOOK) {
            f.push(
                HOME_TEMPLATE,
                "last page data-fp-next",
                "the LAST page has no older link, so nothing on it may carry a real \
                 data-fp-next attribute"
                    .to_owned(),
                Some(&html),
            );
        }
    }
    f.into_vec()
}

/// [`Check::ArchiveIdentity`]: the archive branch (`archive: Some`) is a real, distinct branch.
/// A distinctive probe `archive.name` appears in the archive render and not in the
/// non-archive render of the same template, so the theme branches on `archive` and surfaces
/// its name somewhere, however it styles it. The pager hooks survive alongside the archive,
/// and the empty archive renders (its empty-state copy is the theme's own business).
pub(super) fn archive_identity(theme: &ThemeUnderCheck) -> Vec<Finding> {
    const PROBE_NAME: &str = "Contract-Probe-Archive-Name-x7f2q9";

    let mut f = Findings::new(theme, Check::ArchiveIdentity);
    let non_archive = probes::home(vec![probes::row()], 1);
    if let Some(html) = f.render(HOME_TEMPLATE, "non-archive", &non_archive)
        && html.contains(PROBE_NAME)
    {
        f.push(
            HOME_TEMPLATE,
            "non-archive",
            "the archive probe name appears although no archive was given (the theme must not \
             print it unprompted)"
                .to_owned(),
            Some(&html),
        );
    }

    let mut archive = non_archive.clone();
    archive["archive"] = probes::term_archive_heading(PROBE_NAME, None, 30);
    archive["total"] = 30.into();
    archive["pager"] = probes::archive_pager();
    if let Some(html) = f.render(HOME_TEMPLATE, "archive", &archive) {
        if !html.contains(PROBE_NAME) {
            f.push(
                HOME_TEMPLATE,
                "archive name",
                "the injected archive.name must surface SOMEWHERE when archive is set".to_owned(),
                Some(&html),
            );
        }
        for hook in [PAGER_HOOK, NEXT_HOOK] {
            if !html.contains(hook) {
                f.push(
                    HOME_TEMPLATE,
                    &format!("archive {}", hook.trim_end_matches('>')),
                    format!("the archive shape's pager must keep {hook:?} alongside the archive"),
                    Some(&html),
                );
            }
        }
    }

    // A date archive is the same branch with a period instead of a term: its name surfaces too.
    let mut date_archive = non_archive.clone();
    date_archive["archive"] = probes::date_archive_heading(PROBE_NAME, 1);
    if let Some(html) = f.render(HOME_TEMPLATE, "date archive", &date_archive)
        && !html.contains(PROBE_NAME)
    {
        f.push(
            HOME_TEMPLATE,
            "date archive name",
            "the injected archive.name must surface SOMEWHERE on a date archive too".to_owned(),
            Some(&html),
        );
    }

    let mut archive_empty = non_archive;
    probes::set_rows(&mut archive_empty, Vec::new(), 0);
    archive_empty["archive"] = probes::term_archive_heading(PROBE_NAME, None, 0);
    f.render(HOME_TEMPLATE, "empty archive", &archive_empty);
    f.into_vec()
}

/// [`Check::TermChips`]: a page's term chips surface somewhere on a single page and on a
/// listing row, whatever markup the theme gives them. The probe hands a category-like chip
/// (`hierarchical: true`) and a tag-like one (`hierarchical: false`), each shaped exactly like
/// a real chip ([`crate::content::sample_chip`]), and passes when at least one surfaces its
/// name AND href: a theme may show only one kind (the WordPress look files a post under its
/// categories and leaves tags off listings), but it must show the terms it filters for. The
/// probe hrefs are slash-free: MiniJinja escapes `/` in `.html` templates, and the check only
/// cares that the value passed through.
pub(super) fn term_chips(theme: &ThemeUnderCheck) -> Vec<Finding> {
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
    let chips = Value::Array(
        PROBES
            .iter()
            .map(|&(name, href, taxonomy, hierarchical)| {
                crate::content::sample_chip(name, href, taxonomy, hierarchical)
            })
            .collect(),
    );
    let surfaced = |html: &str| {
        PROBES
            .iter()
            .any(|(name, href, ..)| html.contains(name) && html.contains(href))
    };

    let mut f = Findings::new(theme, Check::TermChips);
    let mut single = probes::single_with_byline();
    single["terms"] = chips.clone();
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

    let mut row = probes::row();
    row["terms"] = chips;
    let home = probes::home(vec![row], 1);
    if let Some(html) = f.render(HOME_TEMPLATE, "listing row", &home)
        && !surfaced(&html)
    {
        f.push(
            HOME_TEMPLATE,
            "listing row",
            "a listing row must surface the name AND href of at least one injected chip (a \
             category-like or a tag-like one) somewhere"
                .to_owned(),
            Some(&html),
        );
    }
    f.into_vec()
}

/// [`Check::CanonicalShapesRender`]: the same breadth of shapes the registry's boot probe
/// renders (single and page-wide, every page template the theme declares, a paginated and an
/// empty front page, a paginated and an empty archive, and `404.html` when the theme ships
/// one, which is optional) render without error. A declared page template renders a Page
/// whose body has several `<h2>` sections, since a template may split the body at its
/// headings. No content is asserted; the other checks go deeper.
pub(super) fn canonical_shapes_render(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::CanonicalShapesRender);
    let single = probes::single_with_byline();
    f.render(SINGLE_TEMPLATE, "single", &single);
    f.render(PAGE_WIDE_TEMPLATE, "page-wide", &single);
    let page = probes::page_with_sections(SECTIONED_BODY);
    for (name, _) in &theme.page_templates {
        f.render(&file_of(name), &format!("{name} page template"), &page);
    }

    let mut home_full = probes::base_ctx();
    home_full["is_home"] = json!(true);
    home_full["archive"] = Value::Null;
    probes::set_rows(&mut home_full, vec![probes::row()], 20);
    home_full["pager"] = probes::first_of_two_pager();
    f.render(HOME_TEMPLATE, "paginated front page", &home_full);
    f.render(
        HOME_TEMPLATE,
        "empty front page",
        &probes::home(Vec::new(), 0),
    );
    f.render(
        HOME_TEMPLATE,
        "paginated archive",
        &probes::archive(
            "Sample Term",
            Some("A sample."),
            vec![probes::row()],
            30,
            probes::archive_pager(),
        ),
    );
    f.render(
        HOME_TEMPLATE,
        "empty archive",
        &probes::archive("Sample Term", None, Vec::new(), 0, Value::Null),
    );
    if theme.engine.has_template(NOT_FOUND_TEMPLATE) {
        f.render(NOT_FOUND_TEMPLATE, "not found", &not_found_sample_context());
    }
    f.into_vec()
}

/// [`Check::SearchOmittedWithoutBackend`]: with `features.search` false, no page shape mounts
/// the search island (`#fp-search` or any `data-fp-island="search"`), since that box could only
/// ever answer "unavailable". Nothing is asserted about search when it IS available.
pub(super) fn search_omitted_without_backend(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let no_search = |mut ctx: Value| {
        ctx["features"] = json!({"search": false});
        ctx
    };
    let mut shapes: Vec<(String, String, Value)> = vec![
        (
            SINGLE_TEMPLATE.to_owned(),
            "single".to_owned(),
            no_search(probes::single()),
        ),
        (
            PAGE_WIDE_TEMPLATE.to_owned(),
            "page-wide".to_owned(),
            no_search(probes::single()),
        ),
    ];
    for (name, _) in &theme.page_templates {
        shapes.push((
            file_of(name),
            format!("{name} page template"),
            no_search(probes::page_with_sections(SECTIONED_BODY)),
        ));
    }
    shapes.push((
        HOME_TEMPLATE.to_owned(),
        "front page".to_owned(),
        no_search(probes::home_bare(Vec::new(), 0)),
    ));
    shapes.push((
        HOME_TEMPLATE.to_owned(),
        "archive".to_owned(),
        no_search(probes::archive(
            "Sample Term",
            Some("A sample."),
            Vec::new(),
            0,
            Value::Null,
        )),
    ));
    if theme.engine.has_template(NOT_FOUND_TEMPLATE) {
        shapes.push((
            NOT_FOUND_TEMPLATE.to_owned(),
            "not found".to_owned(),
            no_search(not_found_sample_context()),
        ));
    }
    if theme.engine.has_template(FORM_RESULT_TEMPLATE) {
        shapes.push((
            FORM_RESULT_TEMPLATE.to_owned(),
            "form result".to_owned(),
            no_search(super::form_result::probe(
                crate::content::FormResultStatus::Invalid,
            )),
        ));
    }

    let mut f = Findings::new(theme, Check::SearchOmittedWithoutBackend);
    for (template, subject, ctx) in shapes {
        let (template, subject) = (template.as_str(), subject.as_str());
        let Some(html) = f.render(template, subject, &ctx) else {
            continue;
        };
        // Either attribute quoting counts as a mount.
        let normalized = html.replace('\'', "\"");
        if normalized.contains(r#"id="fp-search""#)
            || normalized.contains(r#"data-fp-island="search""#)
        {
            f.push(
                template,
                subject,
                "mounts search although `features.search` is false; wrap the mount in \
                 `{% if features.search %}`"
                    .to_owned(),
                Some(&html),
            );
        }
    }
    f.into_vec()
}

/// [`Check::ListingBodyUnescaped`]: showing a listing row's full body (`posts[].body`) is the
/// theme's choice, but a theme that shows it as markup must write it unescaped (`| safe`; core
/// hands it over sanitized), or the reader sees markup as text. Checked on the front page and
/// on a term archive.
pub(super) fn listing_body_unescaped(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::ListingBodyUnescaped);
    for (archive, subject) in [(false, "front page"), (true, "archive")] {
        let ctx = probes::listing_with_probe_body(archive);
        if let Some(html) = f.render(HOME_TEMPLATE, subject, &ctx)
            && html.contains(probes::BODY_PROBE_TAG_ESCAPED)
        {
            f.push(
                HOME_TEMPLATE,
                subject,
                "shows a row's `post.body` escaped; write it with `| safe` (core sanitizes it)"
                    .to_owned(),
                Some(&html),
            );
        }
    }
    f.into_vec()
}
