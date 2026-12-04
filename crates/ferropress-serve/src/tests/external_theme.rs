//! The generic, env-driven external-theme contract checker.

use super::*;
use crate::{Chrome, WidgetBoard};

// ---------------------------------------------------------------------------
// External-theme contract checker — a GENERIC, env-driven structural check any theme
// project consuming this crate can run against its OWN theme dir to prove it stays
// compatible with the shared render contract. This crate asserts NOTHING about any
// particular consuming theme's copy, wording, class names, or scripts — only the
// structural contract every theme must honor: the data-fp-* hook attributes, and that
// `terms`/`archive` context fields actually reach the rendered output somewhere. A
// consuming theme project owns its OWN parity tests for its OWN specific markup/copy/
// script, run from within that project (see this repo's CLAUDE.md).
// ---------------------------------------------------------------------------

/// The bundled example theme's themes dir (`examples/themes`, one folder: `minimal`) — the
/// complete theme `docs/themes.md` walks through. Every contract check below always runs on it,
/// so the documented example can never drift out of the contract.
pub(super) fn example_themes_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes")
}

/// The themes dirs the contract checks run on, each with its registry and the ids of the
/// non-default themes it registered: the bundled example ([`example_themes_dir`]) always, plus
/// `FERROPRESS_EXTERNAL_THEME_DIR` when set — the same themes-directory layout
/// [`crate::themes::ThemeRegistry::load_dir`] scans in production (one subfolder per theme,
/// each a `theme.toml` + the four canonical templates). Unset -> an `eprintln!` explaining how
/// to run these checks against your own theme, and only the example is checked.
fn contract_registries() -> Vec<(crate::themes::ThemeRegistry, Vec<String>)> {
    let example = registered(&example_themes_dir());
    assert!(
        example.1.iter().any(|id| id == "minimal"),
        "the bundled example theme (examples/themes/minimal) must load; run with \
         RUST_LOG=error to see why it was skipped"
    );
    let mut found = vec![example];
    match std::env::var("FERROPRESS_EXTERNAL_THEME_DIR") {
        Ok(dir) => {
            let external = registered(std::path::Path::new(&dir));
            assert_external_themes_found(&dir, external.1.len());
            found.push(external);
        }
        Err(_) => eprintln!(
            "external-theme contract check: FERROPRESS_EXTERNAL_THEME_DIR is not set, so only \
             the bundled example theme is checked (point it at a themes/ dir -- one subfolder \
             per theme, each a theme.toml + the four canonical templates -- to check your own)"
        ),
    }
    found
}

/// `dir`'s registry and the ids of the non-default themes it registered.
fn registered(dir: &std::path::Path) -> (crate::themes::ThemeRegistry, Vec<String>) {
    let registry = crate::themes::ThemeRegistry::load_dir(dir);
    let ids = registry
        .choices()
        .into_iter()
        .map(|c| c.value)
        .filter(|id| id != ferropress_render_form::DEFAULT_THEME)
        .collect();
    (registry, ids)
}

/// Every theme under check (see [`contract_registries`]) as `(id, engine)`.
pub(super) fn external_theme_engines() -> Vec<(String, ThemeEngine)> {
    external_themes()
        .into_iter()
        .map(|(id, engine, _)| (id, engine))
        .collect()
}

/// One theme under check: its id, its engine, and its declared widget areas (`(key, label)`).
type ExternalTheme = (String, ThemeEngine, Vec<(String, String)>);

/// [`external_theme_engines`] plus each theme's declared widget areas, for the widget-area
/// contract check.
fn external_themes() -> Vec<ExternalTheme> {
    contract_registries()
        .into_iter()
        .flat_map(|(registry, ids)| {
            ids.into_iter()
                .map(|id| {
                    let engine = registry.build(&id).expect("a registered theme must build");
                    let areas = registry.widget_areas(&id);
                    (id, engine, areas)
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The asset paths a template names with a LITERAL `asset_url("...")` / `asset_url('...')`
/// call, in order. A dynamic argument (`asset_url(name)`) is not a literal and is skipped.
fn literal_asset_refs(source: &str) -> Vec<String> {
    let source = strip_template_comments(source);
    let mut refs = Vec::new();
    let mut rest = source.as_str();
    while let Some(at) = rest.find("asset_url(") {
        rest = &rest[at + "asset_url(".len()..];
        let arg = rest.trim_start();
        let Some(quote) = arg.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        if let Some(end) = arg[1..].find(quote) {
            refs.push(arg[1..1 + end].to_owned());
        }
    }
    refs
}

/// `source` without its `{# … #}` comments, which never render (an unclosed one runs to the
/// end, as MiniJinja would reject it anyway).
fn strip_template_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("{#") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("#}") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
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

/// Every literal `asset_url(...)` in every template of a theme names a file the theme ships.
/// The boot probe already rejects a theme whose RENDERED branches reference a missing asset;
/// this static scan also covers branches no probe shape reaches (a missing file there would
/// otherwise fail only that live page).
#[test]
fn external_theme_asset_urls_resolve() {
    for (registry, ids) in contract_registries() {
        for id in ids {
            let shipped = registry.asset_paths(&id);
            for (template, source) in registry.template_sources(&id) {
                for path in literal_asset_refs(&source) {
                    assert!(
                        shipped.contains(&path),
                        "{id}: {template} references asset_url({path:?}), but the theme ships \
                         no assets/{path} (shipped: {shipped:?})"
                    );
                }
            }
        }
    }
}

/// Review C7's guard, pulled out as a pure function purely so it's directly,
/// race-freely unit-testable (the real caller above touches the process-global
/// `FERROPRESS_EXTERNAL_THEME_DIR` env var and a real `ThemeRegistry`, neither
/// of which a test should mutate/exercise just to pin down this one invariant).
///
/// `load_dir` is deliberately INFALLIBLE — a misconfigured `dir` (wrong path,
/// an empty directory, a theme folder given directly instead of its PARENT)
/// silently falls back to registering only the built-in theme, which the
/// caller's `!= DEFAULT_THEME` filter then removes, leaving `count == 0`.
/// That's INDISTINGUISHABLE, at that point, from the intentionally-skipped
/// "env var unset" branch — except here the caller explicitly SET the env
/// var, so they clearly meant for real themes to be checked. Silently
/// returning empty made every one of the four `external_theme_*` tests
/// iterate zero times and report as PASSING, having asserted nothing at all —
/// `xtask theme-contract-check` would print "OK" over a directory that was
/// never actually rendered against the shared contract. Fail loudly instead.
fn assert_external_themes_found(dir: &str, count: usize) {
    assert!(
        count > 0,
        "FERROPRESS_EXTERNAL_THEME_DIR={dir} registered ZERO non-default themes -- \
         this almost always means the path is wrong (point it at the PARENT directory \
         that contains one subfolder per theme, each with its own theme.toml -- not a \
         single theme's own folder) or that directory has no theme.toml anywhere under \
         it. Silently continuing here would make every external_theme_* contract test \
         vacuously pass without rendering anything."
    );
}

#[test]
fn external_themes_found_rejects_a_set_but_empty_directory() {
    let result =
        std::panic::catch_unwind(|| assert_external_themes_found("/some/misconfigured/dir", 0));
    assert!(
        result.is_err(),
        "a SET FERROPRESS_EXTERNAL_THEME_DIR that yields zero themes must panic loudly, \
         never silently pass through as \"nothing to check\""
    );
}

#[test]
fn external_themes_found_accepts_a_populated_directory() {
    // Must NOT panic — this is the ordinary, well-configured case.
    assert_external_themes_found("/some/well-formed/themes/dir", 3);
}

/// The base context every contract-checker render below starts from — the shared fields
/// EVERY theme's `home.html`/`single.html` consumes, none of it specific to any one theme's
/// copy or styling.
pub(super) fn contract_probe_base_ctx() -> serde_json::Value {
    serde_json::json!({
        "page_title": "Sample", "page_description": null, "canonical": null,
        "site": {"title": "Sample Site", "tagline": "", "url": "https://example.com", "logo": null, "noindex": false},
        "preview_status": null, "nav": {}, "widgets": {}, "features": {"search": true},
    })
}

/// One listing row as core hands it to `home.html`: every `PostSummary` field, with plain
/// placeholder values (a probe that needs a distinctive value sets its own).
pub(super) fn probe_row() -> serde_json::Value {
    serde_json::json!({
        "title": "A Post", "url": "/a-post", "excerpt": "", "body": "<p>A post.</p>",
        "dateline": null, "author": null, "terms": [], "featured_image": null
    })
}

/// Give a listing probe its rows and the listing's `total` across all its pages (on an
/// archive, the same count as `archive.total`).
pub(super) fn set_rows(ctx: &mut serde_json::Value, rows: Vec<serde_json::Value>, total: usize) {
    ctx["posts"] = serde_json::Value::Array(rows);
    ctx["total"] = total.into();
}

/// Every widget area an external theme DECLARES (`[widget_areas]` in its `theme.toml`) must
/// actually render: a probe widget placed in that area alone has its title and its body
/// surfaced on both a single page and the front page, and the body unescaped (`| safe`, since
/// core hands the theme pre-sanitized HTML). Nothing is assumed about the theme's own wrapper
/// markup; a theme that declares no areas has nothing to check.
#[tokio::test]
async fn external_theme_renders_every_declared_widget_area() {
    const PROBE_TITLE: &str = "Contract-Probe-Widget-Title-w4r7z2";
    const PROBE_HOOK: &str = r#"data-fp-widget="contract-probe-w4r7z2""#;

    for (id, engine, areas) in external_themes() {
        for (area, _) in &areas {
            let widgets = serde_json::json!({ area.as_str(): [{
                "id": 1, "kind": "text", "title": PROBE_TITLE,
                "html": format!("<div {PROBE_HOOK}><p>probe</p></div>"),
            }]});
            let mut single_ctx = contract_probe_base_ctx();
            single_ctx["is_home"] = serde_json::json!(false);
            single_ctx["title"] = serde_json::json!("Sample Post");
            single_ctx["body"] = serde_json::json!("<p>Sample body.</p>");
            single_ctx["terms"] = serde_json::json!([]);
            single_ctx["widgets"] = widgets.clone();
            let mut home_ctx = contract_probe_base_ctx();
            home_ctx["is_home"] = serde_json::json!(true);
            set_rows(&mut home_ctx, Vec::new(), 0);
            home_ctx["widgets"] = widgets;
            // Every page must render with the area filled; the area itself must show up
            // somewhere (a theme may give it only to some page kinds). Render all of them
            // BEFORE looking for the area, so none is skipped once one shows it.
            let pages: Vec<String> = [
                (crate::templates::SINGLE_TEMPLATE, &single_ctx),
                (crate::templates::HOME_TEMPLATE, &home_ctx),
            ]
            .into_iter()
            .map(|(template, ctx)| {
                engine.render(template, ctx).unwrap_or_else(|e| {
                    panic!("{id}: {template} must render with a `{area}` widget: {e}")
                })
            })
            .collect();
            assert!(
                pages
                    .iter()
                    .any(|html| html.contains(PROBE_TITLE) && html.contains(PROBE_HOOK)),
                "{id}: the declared `{area}` widget area must render its widgets' title and \
                 unescaped body on a single or home page"
            );
        }
    }
}

/// An external theme's pager markup must carry the three D3 endless-scroll hook attributes
/// (`data-fp-rows`/`data-fp-pager`/`data-fp-next`) — the structural contract a loader script
/// (whichever theme ships one) depends on, regardless of that theme's own class names or
/// wording. Both a page with an OLDER link (page 1) and one without (the last page) are
/// checked, so the "spent" branch is exercised too.
#[tokio::test]
async fn external_theme_carries_the_pager_hook_contract() {
    for (id, engine) in external_theme_engines() {
        let mut page1 = contract_probe_base_ctx();
        page1["is_home"] = serde_json::json!(true);
        page1["archive"] = serde_json::Value::Null;
        set_rows(&mut page1, vec![probe_row()], 20);
        page1["pager"] =
            serde_json::json!({"older": "/page/2", "newer": null, "page": 1, "total_pages": 2});
        let html1 = engine
            .render(crate::templates::HOME_TEMPLATE, &page1)
            .unwrap_or_else(|e| panic!("{id}: home.html must render page 1 with a pager: {e}"));
        // Trailing `>` distinguishes the real (boolean) HTML attribute from a script's own
        // `[data-fp-rows]`-style selector-string mentions — a bare `contains("data-fp-rows")`
        // would pass vacuously even with no real markup attribute at all.
        for hook in ["data-fp-rows>", "data-fp-pager>", "data-fp-next>"] {
            assert!(
                html1.contains(hook),
                "{id}: page 1 must carry {hook:?}; was:\n{html1}"
            );
        }

        let mut page2 = page1.clone();
        page2["pager"] =
            serde_json::json!({"older": null, "newer": "/", "page": 2, "total_pages": 2});
        let html2 = engine
            .render(crate::templates::HOME_TEMPLATE, &page2)
            .unwrap_or_else(|e| panic!("{id}: home.html must render the last page too: {e}"));
        assert!(html2.contains("data-fp-pager>"), "{id}: page 2: {html2}");
        assert!(
            !html2.contains("data-fp-next>"),
            "{id}: the LAST page has no older link, so nothing on it may carry a real \
             data-fp-next attribute; was:\n{html2}"
        );
    }
}

/// An external theme's archive branch (`archive: Some`) must be a REAL, DISTINCT branch from
/// the non-archive listing — not just accept the field without using it. Verified
/// structurally, with no assumption about the theme's own wording: a distinctive probe string
/// injected as `archive.name` must appear in the archive-shaped render and must NOT appear in
/// the non-archive render of the identical template — proving the theme actually branches on
/// `archive` and surfaces its `name` somewhere, without this crate asserting anything about
/// HOW (what heading text, what class) it does so. The pager hooks (already contract-checked
/// above) must also survive alongside `archive: Some` — the two branches are independent. The
/// empty-archive shape (zero rows, no pager) is checked only for a clean render — its
/// empty-state COPY is entirely the theme's own design, out of scope for this crate.
#[tokio::test]
async fn external_theme_surfaces_the_archive_identity_and_keeps_pager_hooks() {
    const PROBE_NAME: &str = "Contract-Probe-Archive-Name-x7f2q9";

    for (id, engine) in external_theme_engines() {
        let mut non_archive = contract_probe_base_ctx();
        non_archive["is_home"] = serde_json::json!(true);
        non_archive["archive"] = serde_json::Value::Null;
        non_archive["pager"] = serde_json::Value::Null;
        set_rows(&mut non_archive, vec![probe_row()], 1);
        let non_archive_html = engine
            .render(crate::templates::HOME_TEMPLATE, &non_archive)
            .unwrap_or_else(|e| panic!("{id}: home.html must render the non-archive shape: {e}"));
        assert!(
            !non_archive_html.contains(PROBE_NAME),
            "{id}: a probe string never injected must not appear (sanity check on the fixture \
             itself); was:\n{non_archive_html}"
        );

        let mut archive = non_archive.clone();
        archive["archive"] =
            serde_json::json!({"name": PROBE_NAME, "description": null, "total": 30});
        archive["total"] = 30.into();
        archive["pager"] = serde_json::json!({
            "older": "/archive-probe/page/2", "newer": null, "page": 1, "total_pages": 3
        });
        let archive_html = engine
            .render(crate::templates::HOME_TEMPLATE, &archive)
            .unwrap_or_else(|e| panic!("{id}: home.html must render the archive shape: {e}"));
        assert!(
            archive_html.contains(PROBE_NAME),
            "{id}: the injected archive.name must surface SOMEWHERE when archive: Some; \
             was:\n{archive_html}"
        );
        assert!(
            archive_html.contains("data-fp-pager>") && archive_html.contains("data-fp-next>"),
            "{id}: the archive shape's pager hooks must survive alongside archive: Some; \
             was:\n{archive_html}"
        );

        let mut archive_empty = non_archive;
        set_rows(&mut archive_empty, Vec::new(), 0);
        archive_empty["archive"] =
            serde_json::json!({"name": PROBE_NAME, "description": null, "total": 0});
        engine
            .render(crate::templates::HOME_TEMPLATE, &archive_empty)
            .unwrap_or_else(|e| panic!("{id}: home.html must render the empty-archive shape: {e}"));
    }
}

/// An external theme must surface a `terms` chip's `name`/`href` SOMEWHERE in the rendered
/// output, on both a single-entity page and a listing row — without this crate assuming
/// anything about the theme's own markup (class names, element type). Verified with
/// distinctive injected probe values so the check can't accidentally match unrelated theme
/// chrome (CSS, boilerplate copy). The probe href is deliberately slash-free — MiniJinja
/// autoescapes `/` to `&#x2f;` on `.html`-named templates, and this check cares only that the
/// raw value passed through, not about matching a realistic-looking path.
#[tokio::test]
async fn external_theme_surfaces_injected_chip_identity() {
    const PROBE_CHIP_NAME: &str = "Contract-Probe-Chip-Name-k3n8x1";
    const PROBE_CHIP_HREF: &str = "contract-probe-chip-href-k3n8x1";

    for (id, engine) in external_theme_engines() {
        let mut single_ctx = contract_probe_base_ctx();
        single_ctx["is_home"] = serde_json::json!(false);
        single_ctx["title"] = serde_json::json!("Sample Post");
        single_ctx["dateline"] = serde_json::json!("January 1, 2026");
        single_ctx["kicker"] = serde_json::json!("Notes");
        single_ctx["author"] = serde_json::json!("A. Writer");
        single_ctx["author_initials"] = serde_json::json!("AW");
        single_ctx["featured_image"] = serde_json::Value::Null;
        single_ctx["body"] = serde_json::json!("<p>Sample body.</p>");
        single_ctx["terms"] =
            serde_json::json!([{"name": PROBE_CHIP_NAME, "href": PROBE_CHIP_HREF}]);
        let single_html = engine
            .render(crate::templates::SINGLE_TEMPLATE, &single_ctx)
            .unwrap_or_else(|e| panic!("{id}: single.html must render with a term chip: {e}"));
        assert!(
            single_html.contains(PROBE_CHIP_NAME) && single_html.contains(PROBE_CHIP_HREF),
            "{id}: single.html must surface the chip's injected name AND href somewhere; \
             was:\n{single_html}"
        );

        let mut home_ctx = contract_probe_base_ctx();
        home_ctx["is_home"] = serde_json::json!(true);
        home_ctx["archive"] = serde_json::Value::Null;
        home_ctx["pager"] = serde_json::Value::Null;
        let mut row = probe_row();
        row["terms"] = serde_json::json!([{"name": PROBE_CHIP_NAME, "href": PROBE_CHIP_HREF}]);
        set_rows(&mut home_ctx, vec![row], 1);
        let home_html = engine
            .render(crate::templates::HOME_TEMPLATE, &home_ctx)
            .unwrap_or_else(|e| panic!("{id}: home.html must render a listing row's chip: {e}"));
        assert!(
            home_html.contains(PROBE_CHIP_NAME) && home_html.contains(PROBE_CHIP_HREF),
            "{id}: a listing row's chip must surface its injected name AND href somewhere; \
             was:\n{home_html}"
        );
    }
}

/// An external theme must smoke-render the SAME full set of canonical context shapes
/// `ThemeRegistry::load_dir`'s own "registered ⇒ renderable" boot probe does (see
/// `themes::load_theme`) — single/page-wide, a paginated home galley, an empty home galley, a
/// paginated archive, and an empty archive. The other `external_theme_*` tests above already
/// cover most of these with DEEPER structural assertions; this one exists purely for BREADTH,
/// so a theme that renders cleanly at `cargo test` time here is proven to also pass Ferropress's
/// own boot-time smoke test on every shape it would actually be probed against — no error is
/// the only bar (each shape's specific content is somebody else's job to assert on: the
/// structural tests above, or the consuming theme's OWN parity tests).
#[tokio::test]
async fn external_theme_smoke_renders_every_canonical_shape() {
    for (id, engine) in external_theme_engines() {
        let mut single_ctx = contract_probe_base_ctx();
        single_ctx["is_home"] = serde_json::json!(false);
        single_ctx["title"] = serde_json::json!("Sample Post");
        single_ctx["dateline"] = serde_json::json!("January 1, 2026");
        single_ctx["kicker"] = serde_json::json!("Notes");
        single_ctx["author"] = serde_json::json!("A. Writer");
        single_ctx["author_initials"] = serde_json::json!("AW");
        single_ctx["featured_image"] = serde_json::Value::Null;
        single_ctx["body"] = serde_json::json!("<p>Sample body.</p>");
        single_ctx["terms"] = serde_json::json!([]);
        engine
            .render(crate::templates::SINGLE_TEMPLATE, &single_ctx)
            .unwrap_or_else(|e| panic!("{id}: single.html must smoke-render: {e}"));
        engine
            .render(crate::templates::PAGE_WIDE_TEMPLATE, &single_ctx)
            .unwrap_or_else(|e| panic!("{id}: page-wide.html must smoke-render: {e}"));

        let mut home_full = contract_probe_base_ctx();
        home_full["is_home"] = serde_json::json!(true);
        home_full["archive"] = serde_json::Value::Null;
        set_rows(&mut home_full, vec![probe_row()], 20);
        home_full["pager"] =
            serde_json::json!({"older": "/page/2", "newer": null, "page": 1, "total_pages": 2});
        engine
            .render(crate::templates::HOME_TEMPLATE, &home_full)
            .unwrap_or_else(|e| {
                panic!("{id}: home.html (paginated galley) must smoke-render: {e}")
            });

        let mut home_empty = contract_probe_base_ctx();
        home_empty["is_home"] = serde_json::json!(true);
        home_empty["archive"] = serde_json::Value::Null;
        home_empty["pager"] = serde_json::Value::Null;
        set_rows(&mut home_empty, Vec::new(), 0);
        engine
            .render(crate::templates::HOME_TEMPLATE, &home_empty)
            .unwrap_or_else(|e| panic!("{id}: home.html (empty galley) must smoke-render: {e}"));

        let mut archive_full = contract_probe_base_ctx();
        archive_full["is_home"] = serde_json::json!(false);
        archive_full["pager"] = serde_json::json!({
            "older": "/archive-probe/page/2", "newer": null, "page": 1, "total_pages": 3
        });
        set_rows(&mut archive_full, vec![probe_row()], 30);
        archive_full["archive"] =
            serde_json::json!({"name": "Sample Term", "description": "A sample.", "total": 30});
        engine
            .render(crate::templates::HOME_TEMPLATE, &archive_full)
            .unwrap_or_else(|e| {
                panic!("{id}: home.html (paginated archive) must smoke-render: {e}")
            });

        let mut archive_empty = contract_probe_base_ctx();
        archive_empty["is_home"] = serde_json::json!(false);
        archive_empty["pager"] = serde_json::Value::Null;
        set_rows(&mut archive_empty, Vec::new(), 0);
        archive_empty["archive"] =
            serde_json::json!({"name": "Sample Term", "description": null, "total": 0});
        engine
            .render(crate::templates::HOME_TEMPLATE, &archive_empty)
            .unwrap_or_else(|e| panic!("{id}: home.html (empty archive) must smoke-render: {e}"));

        // `404.html` is OPTIONAL (a theme without one gets core's fallback page), but one that
        // ships must render the not-found shape `render_not_found` produces.
        if engine.has_template(crate::templates::NOT_FOUND_TEMPLATE) {
            engine
                .render(
                    crate::templates::NOT_FOUND_TEMPLATE,
                    &crate::themes::not_found_sample_context(),
                )
                .unwrap_or_else(|e| panic!("{id}: 404.html must smoke-render: {e}"));
        }
    }
}

/// A theme offers search only when the server has a backend for it: with `features.search`
/// false, no page shape mounts the search island (`#fp-search` or any
/// `data-fp-island="search"`), since that box could only ever answer "unavailable". Nothing is
/// asserted about whether or where a theme offers search when it IS available.
#[tokio::test]
async fn external_theme_omits_search_without_a_backend() {
    let no_search = |mut ctx: serde_json::Value| {
        ctx["features"] = serde_json::json!({"search": false});
        ctx
    };
    for (id, engine) in external_theme_engines() {
        let mut single = no_search(contract_probe_base_ctx());
        single["is_home"] = serde_json::json!(false);
        single["title"] = serde_json::json!("Sample Post");
        single["body"] = serde_json::json!("<p>Sample body.</p>");
        single["terms"] = serde_json::json!([]);
        let mut home = no_search(contract_probe_base_ctx());
        home["is_home"] = serde_json::json!(true);
        set_rows(&mut home, Vec::new(), 0);
        let mut archive = no_search(contract_probe_base_ctx());
        archive["is_home"] = serde_json::json!(false);
        archive["pager"] = serde_json::Value::Null;
        set_rows(&mut archive, Vec::new(), 0);
        archive["archive"] =
            serde_json::json!({"name": "Sample Term", "description": "A sample.", "total": 0});
        let mut shapes = vec![
            ("single.html", crate::templates::SINGLE_TEMPLATE, single),
            ("home.html", crate::templates::HOME_TEMPLATE, home),
            (
                "home.html (archive)",
                crate::templates::HOME_TEMPLATE,
                archive,
            ),
        ];
        if engine.has_template(crate::templates::NOT_FOUND_TEMPLATE) {
            shapes.push((
                "404.html",
                crate::templates::NOT_FOUND_TEMPLATE,
                no_search(crate::themes::not_found_sample_context()),
            ));
        }
        for (name, template, ctx) in shapes {
            let html = engine
                .render(template, &ctx)
                .unwrap_or_else(|e| panic!("{id}: {name} must render: {e}"));
            // Either attribute quoting counts as a mount.
            let html = html.replace('\'', "\"");
            assert!(
                !html.contains(r#"id="fp-search""#) && !html.contains(r#"data-fp-island="search""#),
                "{id}: {name} mounts search although `features.search` is false; \
                 wrap the mount in `{{% if features.search %}}`"
            );
        }
    }
}

/// The endless-scroll script lives in the SHARED base chrome (present on every page, matching
/// where the APG disclosure-nav controller already lives), so a single-post permalink page —
/// which has no pager at all — still ships the script text, but the DOM hooks it depends on
/// (`data-fp-rows`/`data-fp-pager`/`data-fp-next`) are structurally ABSENT there. That absence
/// is exactly what the script's own early-return guard (`if (!rows || !pagerNav || !nextEl...)
/// return;`) turns into a silent no-op at runtime — a Rust test can prove the absence (the
/// precondition), not the runtime branch itself (covered by the real-browser verification).
#[tokio::test]
async fn endless_scroll_script_is_a_structural_noop_on_a_single_post_page() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        &format!("/{SLUG}"),
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    assert!(
        html.contains("IntersectionObserver"),
        "the shared chrome still ships the script on a single-post page; was:\n{html}"
    );
    // The script's OWN source references these same hook names as bracketed CSS-selector
    // strings ('[data-fp-rows]', …), so a bare `contains(hook)` would be vacuous (the same
    // class of bug the D2/D3 pager tests already hit). A real markup ATTRIBUTE always ends
    // the hook name with `>` (a bare boolean attribute immediately closing its tag); the
    // script's references never do — they end with `]'`. Check that distinguishing form.
    for hook in ["data-fp-rows>", "data-fp-pager>", "data-fp-next>"] {
        assert!(
            !html.contains(hook),
            "a single-post page has no listing, so it must carry no {hook:?} markup attribute \
             — the script's early-return guard relies on this absence; was:\n{html}"
        );
    }
}
