//! Loading + validating a theme tree ([`ThemeFiles`], from a folder or from memory): read its
//! manifest + templates, then compile and smoke-render every production shape so the
//! registry's `registered ⇒ renderable` invariant holds (a broken theme is rejected at load,
//! never on a live page).

use std::collections::BTreeMap;
use std::sync::Arc;

use ferropress_core::entity::is_valid_plugin_id;

use super::assets::{ASSETS_DIR, ThemeAssets};
use super::files::{MANIFEST, ThemeFiles};
use super::settings::{ThemeSettings, undeclared_references};
use super::{ThemeManifest, ThemeSources, default_locations, register_engine};
use crate::templates::BASE_TEMPLATE;
use crate::templates::{HOME_TEMPLATE, NOT_FOUND_TEMPLATE, PAGE_WIDE_TEMPLATE, SINGLE_TEMPLATE};

/// Load + VALIDATE one theme tree. Returns `(id, sources)` only if `theme.toml` is present
/// and parses with a valid id, all four canonical templates are present and UTF-8, its
/// `assets/` files form a valid [`ThemeAssets`] set, and the theme both compiles and
/// smoke-renders, so the registry's `registered ⇒ renderable` invariant holds and a broken
/// theme is rejected at load rather than failing a later boot or render. Any problem is an
/// `Err(String)` the caller logs and skips (or, for a stored edit, shows its author).
///
/// The tree's source does not matter: a folder ([`ThemeFiles::read_dir`]) and a stored
/// revision ([`ThemeFiles::new`]) load through this one function, so the same bytes give the
/// same theme, down to its asset version.
pub(super) fn load_theme(files: ThemeFiles) -> Result<(String, ThemeSources), String> {
    let mut texts = BTreeMap::new();
    let mut asset_files = BTreeMap::new();
    for (path, bytes) in files.into_map() {
        match path
            .strip_prefix(ASSETS_DIR)
            .and_then(|p| p.strip_prefix('/'))
        {
            Some(rel) => {
                asset_files.insert(rel.to_owned(), bytes);
            }
            None => {
                let text = String::from_utf8(bytes)
                    .map_err(|e| format!("{path} is not valid UTF-8: {e}"))?;
                texts.insert(path, text);
            }
        }
    }
    let text = texts
        .remove(MANIFEST)
        .ok_or_else(|| format!("the theme has no {MANIFEST}"))?;
    let manifest: ThemeManifest =
        toml::from_str(&text).map_err(|e| format!("parsing {MANIFEST}: {e}"))?;

    let id = manifest.id.trim().to_owned();
    if !is_valid_plugin_id(&id) {
        return Err(format!(
            "invalid theme id {id:?} (expected a non-empty, dot-free ASCII id)"
        ));
    }
    let label = manifest
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.clone());

    let mut take = |file: &str| -> Result<String, String> {
        texts
            .remove(file)
            .ok_or_else(|| format!("the theme has no {file}"))
    };
    // A `[menus]` table declares this theme's nav locations (key → human label); absent/empty
    // falls back to the default single `primary`. Sorted by key for the stable order the admin
    // assign UI lists them in.
    let locations = match manifest.menus {
        Some(map) if !map.is_empty() => map.into_iter().collect(),
        _ => default_locations(),
    };
    let widget_areas = widget_areas(manifest.widget_areas)?;
    let settings = ThemeSettings::from_manifest(manifest.settings)?;
    let sources = ThemeSources {
        label,
        base: take(BASE_TEMPLATE)?,
        single: take(SINGLE_TEMPLATE)?,
        home: take(HOME_TEMPLATE)?,
        page_wide: take(PAGE_WIDE_TEMPLATE)?,
        not_found: texts.remove(NOT_FOUND_TEMPLATE),
        locations,
        widget_areas,
        assets: Arc::new(
            ThemeAssets::from_files(asset_files).map_err(|e| format!("loading assets: {e}"))?,
        ),
        settings,
    };

    // registered ⇒ renderable: compile all four templates AND smoke-render each in EVERY
    // production shape a real request can hit, so a syntax error OR a render-time-only fault (a
    // bad `{% extends %}`, or an `{% include %}` of an unregistered partial — resolved lazily at
    // render, not by `add_template`) is caught HERE, never at a later boot's `ThemeHandle::new`
    // or on a live page. single/page-wide are only ever framed with `is_home = false` (the front
    // page is the sole `is_home = true`); the home galley runs both populated and empty. (The
    // engine + contexts are throwaway; only the validated sources are kept.)
    // `asset_url` is live here, so a template referencing an asset the theme does not ship
    // fails this smoke render and the theme is rejected at load, naming the missing path.
    // `theme_settings` holds the declared defaults, the values a fresh site renders with.
    let engine = register_engine(&id, &sources, &sources.settings.defaults())
        .map_err(|e| format!("compiling templates: {e}"))?;
    reject_undeclared_settings(&engine, &sources.settings)?;
    let empty = serde_json::json!([]);
    let one_post = serde_json::json!([{
        "title": "Sample Post", "url": "/sample-post", "excerpt": "An excerpt.",
        "body": "<p>Sample <strong>body</strong>.</p>",
        "dateline": "January 1, 2026", "author": "A. Writer",
        "terms": sample_terms(), "featured_image": "/media/00000000-0000-4000-8000-000000000000"
    }]);
    let single_ctx = sample_context(false, empty.clone());
    // A multi-page home galley (`pager: Some`) — the home twin of the archive-paged shape
    // below; `home_empty` deliberately stays pager-less (an empty galley never paginates).
    let mut home_full = sample_context(true, one_post.clone());
    if let Some(obj) = home_full.as_object_mut() {
        obj.insert(
            "pager".to_owned(),
            serde_json::json!({
                "older": "/page/2",
                "newer": null,
                "page": 1,
                "total_pages": 2
            }),
        );
    }
    let home_empty = sample_context(true, empty.clone());
    // A term-archive listing (`archive: Some`) is a DISTINCT branch of the same HOME_TEMPLATE
    // (the eyebrow swaps for the heading) — exercised here so a theme whose archive markup is
    // structurally broken (bad `{% if %}`/`{% endif %}` nesting) is caught at load, not on a
    // live category/tag page. This shape's `total` (3) fits on one page, so `pager` is
    // deliberately left unset here — the PAGINATED archive shape below is what exercises
    // `pager: Some`.
    // F10 (review finding C13): `compose_archive` NEVER produces `is_home: true` — an archive
    // is never the front page (see `HomeCtx`'s own doc comment) — so every archive probe shape
    // below is built with `is_home = false` from the start (not `sample_context(true, ..)`
    // patched afterward), so it propagates correctly into the sample nav's OWN `aria_current`
    // too, not just the top-level field. Before this fix, all three archive shapes carried a
    // (archive: Some, is_home: true) combination production can never emit, while the converse
    // (archive: Some, is_home: false) it ALWAYS emits was never probed at all — any
    // render-time-only fault gated on `is_home` being false inside the archive branch was
    // invisible to this "registered ⇒ renderable" smoke test.
    let mut home_archive = sample_context(false, one_post.clone());
    if let Some(obj) = home_archive.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Fiction — Sample Site"),
        );
        obj.insert(
            "archive".to_owned(),
            serde_json::json!({
                "name": "Fiction",
                "description": "Stories that could have happened, but didn't.",
                "total": 3
            }),
        );
    }
    // A term archive that SPANS MULTIPLE PAGES (`pager: Some`) — until now NO probe shape ever
    // set `pager` at all, so the whole `{% if pager %}` block (the older/newer links + the D3
    // endless-scroll hooks `data-fp-pager`/`data-fp-next`, which share this exact markup on
    // both home and an archive) was never exercised at theme load; a theme with a broken pager
    // block would pass registration and only blow up on a live paginated request. Page 1 shape:
    // an "older" link, no "newer" (mirrors `build_pager`'s real output for page 1 of N>1).
    let mut home_archive_paged = sample_context(false, one_post); // F10, see home_archive above
    if let Some(obj) = home_archive_paged.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Fiction — Sample Site"),
        );
        obj.insert(
            "archive".to_owned(),
            serde_json::json!({
                "name": "Fiction",
                "description": "Stories that could have happened, but didn't.",
                "total": 30
            }),
        );
        obj.insert(
            "pager".to_owned(),
            serde_json::json!({
                "older": "/category/fiction/page/2",
                "newer": null,
                "page": 1,
                "total_pages": 3
            }),
        );
    }
    // An EMPTY term archive — `archive: Some` but zero rows and no pager (a category/tag with
    // zero, or only unpublished, posts). Exercises the archive-specific empty-state copy (the
    // twin of `home_empty`'s site-wide empty state), which is a DIFFERENT branch than the
    // plain `is_home` empty shape above (`{% if archive %}...{% else %}...{% endif %}` inside
    // the empty-state paragraph itself).
    let mut archive_empty = sample_context(false, empty); // F10, see home_archive above
    if let Some(obj) = archive_empty.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Fiction — Sample Site"),
        );
        obj.insert(
            "archive".to_owned(),
            serde_json::json!({
                "name": "Fiction",
                "description": null,
                "total": 0
            }),
        );
    }
    for (template, ctx) in [
        (SINGLE_TEMPLATE, &single_ctx),
        (PAGE_WIDE_TEMPLATE, &single_ctx),
        (HOME_TEMPLATE, &home_full),
        (HOME_TEMPLATE, &home_empty),
        (HOME_TEMPLATE, &home_archive),
        (HOME_TEMPLATE, &home_archive_paged),
        (HOME_TEMPLATE, &archive_empty),
    ] {
        // F10 (review finding C13): every probe context here must match a shape production can
        // actually emit — `archive: Some` and `is_home: true` never coexist (`compose_archive`
        // always sets `is_home: false`; see `HomeCtx`'s own doc comment). A `debug_assert` keeps
        // this self-checking against a future probe shape that forgets it, rather than relying
        // on a human re-reading this list every time it grows.
        debug_assert!(
            archive_and_is_home_pairing_is_valid(ctx),
            "a boot-probe context must never pair archive: Some with is_home: true — production \
             can never emit that combination"
        );
        engine
            .render(template, ctx)
            .map_err(|e| format!("rendering {template}: {e}"))?;
    }
    // The optional `404.html`, when shipped, is held to the same `registered ⇒ renderable` bar
    // with the shape `render_not_found` produces, so a broken one rejects the theme at load
    // rather than turning every miss into core's fallback page.
    if engine.has_template(NOT_FOUND_TEMPLATE) {
        engine
            .render(NOT_FOUND_TEMPLATE, &not_found_sample_context())
            .map_err(|e| format!("rendering {NOT_FOUND_TEMPLATE}: {e}"))?;
    }
    Ok((id, sources))
}

/// Validate a manifest's `[widget_areas]` table into `(key, label)` pairs in key order. A key
/// must be a valid area key (the plugin-id charset) without the `_` prefix, which is reserved
/// for system areas such as the inactive parking area; a blank label falls back to the key. A
/// bad key rejects the whole theme, so an area the admin could never place a widget into is
/// caught at load.
fn widget_areas(table: Option<BTreeMap<String, String>>) -> Result<Vec<(String, String)>, String> {
    table
        .unwrap_or_default()
        .into_iter()
        .map(|(key, label)| {
            if !is_valid_plugin_id(&key) || key.starts_with('_') {
                return Err(format!(
                    "invalid widget area key {key:?} (expected letters, digits, `-` or `_`, \
                     not starting with `_`)"
                ));
            }
            let label = label.trim();
            let label = if label.is_empty() {
                key.clone()
            } else {
                label.to_owned()
            };
            Ok((key, label))
        })
        .collect()
}

/// The probe context for `404.html`: the shared chrome fields of [`sample_context`] with the
/// not-found fields `render_not_found` sets (`title`, the requested `path`, `noindex`). Shared
/// with the external-theme contract check so both validate the same shape.
pub(crate) fn not_found_sample_context() -> serde_json::Value {
    let mut ctx = sample_context(false, serde_json::json!([]));
    if let Some(obj) = ctx.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Page not found — Sample Site"),
        );
        obj.insert("title".to_owned(), serde_json::json!("Page not found"));
        obj.insert("path".to_owned(), serde_json::json!("/no-such-page"));
        obj.insert("canonical".to_owned(), serde_json::Value::Null);
        obj.insert("page_description".to_owned(), serde_json::Value::Null);
        if let Some(site) = obj.get_mut("site").and_then(|s| s.as_object_mut()) {
            site.insert("noindex".to_owned(), serde_json::json!(true));
        }
    }
    ctx
}

/// Whether `ctx` pairs `archive`/`is_home` a way production can actually emit (F10 / review
/// finding C13): `compose_archive` always sets `is_home: false` — an archive is never the
/// front page — so `archive: Some` alongside `is_home: true` is a combination no real render
/// ever produces. `false` for that ONE illegal pairing; `true` for every other combination
/// (including a context with no `archive` key at all, treated as `None`). A free function (not
/// inlined into the probe loop) so it is independently unit-testable — see
/// [`super::tests::archive_and_is_home_pairing_rejects_only_the_impossible_combination`].
pub(super) fn archive_and_is_home_pairing_is_valid(ctx: &serde_json::Value) -> bool {
    let has_archive = ctx.get("archive").is_some_and(|a| !a.is_null());
    let is_home = ctx.get("is_home") == Some(&serde_json::json!(true));
    !(has_archive && is_home)
}

/// A representative render context covering the full shared contract (see `content.rs`), used to
/// smoke-render a candidate theme at load. `is_home` + `posts` are varied by the caller so every
/// branch a real request hits is exercised; all other fields are present so a well-formed theme
/// renders cleanly (MiniJinja is lenient on undefined, so the check flags structural errors — bad
/// `extends`/`include`/block/syntax — not missing optional data).
pub(crate) fn sample_context(is_home: bool, posts: serde_json::Value) -> serde_json::Value {
    // A representative nav map covering every shape the theme's `nav.*` loops must render: a
    // current top-level link, an external new-tab link, and an unresolvable PARENT (href:null)
    // that survives as a label-only entry keeping a resolvable child — plus a footer location.
    // So a theme whose masthead/footer loops are structurally broken (bad macro/extends/include)
    // is caught at load, not on a live page (the `registered ⇒ renderable` invariant now covers nav).
    let menus = serde_json::json!({
        "primary": [
            {"label": "Home", "href": "/", "new_tab": false, "aria_current": is_home, "children": []},
            {"label": "Guides", "href": null, "new_tab": false, "aria_current": false, "children": [
                {"label": "Getting Started", "href": "/guides/start", "new_tab": false, "aria_current": false, "children": []}
            ]},
            {"label": "External", "href": "https://example.com", "new_tab": true, "aria_current": false, "children": []}
        ],
        "footer": [
            {"label": "Colophon", "href": "/colophon", "new_tab": false, "aria_current": false, "children": []}
        ]
    });
    serde_json::json!({
        "page_title": "Sample",
        "page_description": "A sample page.",
        "canonical": "https://example.com/sample",
        "site": {"title": "Sample Site", "tagline": "A tagline", "url": "https://example.com", "logo": null, "noindex": false},
        "is_home": is_home,
        "preview_status": null,
        "nav": menus,
        "features": {"search": true},
        "title": "Sample Post",
        "dateline": "January 1, 2026",
        "kicker": "Notes",
        "author": "A. Writer",
        "author_initials": "AW",
        "featured_image": null,
        "terms": sample_terms(),
        "meta": {
            "title": "Sample Post", "description": "A sample page.", "type": "article",
            "site_name": "Sample Site", "url": "https://example.com/sample",
            "image": "https://example.com/media/00000000-0000-4000-8000-000000000000",
            "twitter_card": "summary_large_image"
        },
        "body": "<p>Sample <strong>body</strong>.</p>",
        "total": posts.as_array().map_or(0, Vec::len),
        "posts": posts,
        "widgets": sample_widgets()
    })
}

/// Representative term chips: one from a hierarchical (category-like) taxonomy and one from a
/// flat (tag-like) one, so a theme that shows the two kinds apart renders both branches.
fn sample_terms() -> serde_json::Value {
    serde_json::json!([
        {"name": "Fiction", "href": "/category/fiction", "taxonomy": "category", "hierarchical": true},
        {"name": "Space Opera", "href": "/tag/space-opera", "taxonomy": "tag", "hierarchical": false}
    ])
}

/// A representative `widgets` map: a sidebar with a titled and an untitled widget, and a footer
/// area, so a theme's `{% for w in widgets.<area> %}` loops are smoke-rendered at load.
fn sample_widgets() -> serde_json::Value {
    serde_json::json!({
        "sidebar": [
            {"id": 1, "kind": "recent_posts", "title": "Recent Posts",
             "html": "<ul class=\"fp-widget-list\" data-fp-widget=\"recent_posts\"><li><a href=\"/sample-post\">Sample Post</a></li></ul>"},
            {"id": 2, "kind": "text", "title": "",
             "html": "<div class=\"fp-widget-text\" data-fp-widget=\"text\"><p>Hello.</p></div>"}
        ],
        "footer": [
            {"id": 3, "kind": "meta", "title": "Meta",
             "html": "<ul class=\"fp-widget-list\" data-fp-widget=\"meta\"><li><a href=\"/admin\">Log in</a></li></ul>"}
        ]
    })
}

/// Reject a theme whose templates read a `theme_settings.<key>` its `[settings]` does not
/// declare: undeclared, it would render as nothing on every page, silently. Static, so only
/// `theme_settings.<key>` written out in a template is seen.
fn reject_undeclared_settings(
    engine: &ferropress_theme::ThemeEngine,
    declared: &ThemeSettings,
) -> Result<(), String> {
    for name in [
        BASE_TEMPLATE,
        SINGLE_TEMPLATE,
        HOME_TEMPLATE,
        PAGE_WIDE_TEMPLATE,
        NOT_FOUND_TEMPLATE,
    ] {
        let Some(variables) = engine.referenced_variables(name) else {
            continue;
        };
        let missing = undeclared_references(&variables, declared);
        if !missing.is_empty() {
            return Err(format!(
                "{name} reads theme_settings.{} but theme.toml's [settings] does not declare it",
                missing.join(", theme_settings.")
            ));
        }
    }
    Ok(())
}
