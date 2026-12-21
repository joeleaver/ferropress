//! Loading + validating a theme tree ([`ThemeFiles`], from a folder or from memory): read its
//! manifest + templates, then compile and smoke-render every production shape so the
//! registry's `registered ⇒ renderable` invariant holds (a broken theme is rejected at load,
//! never on a live page).
//!
//! The registry needs only "loads or not, and why" ([`load_theme`]). The theme-editing
//! validation gate needs more: which stage failed, the file and line where the template engine
//! or the TOML parser gives one, and how large each smoke render came out. [`load_theme_detailed`]
//! gives that; [`load_theme`] is the same load with the error flattened to its message, so
//! there is one loader, not two.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use ferropress_core::entity::is_valid_plugin_id;
use ferropress_theme::{SandboxLimits, ThemeEngine, ThemeError};

use super::assets::{ASSETS_DIR, ThemeAssets};
use super::files::is_page_template_file;
use super::files::{MANIFEST, ThemeFiles};
use super::host_retry::{HOST_ATTEMPTS, is_host_failure, retry_blocking};
use super::listing::ListingOptions;
use super::samples::{
    archive_and_is_home_pairing_is_valid, form_result_sample_context, not_found_sample_context,
    page_template_sample_context, search_sample_context, smoke_shapes,
};
use super::settings::{ThemeSettings, undeclared_references};
use super::{
    PageTemplateSource, ThemeManifest, ThemeSources, default_locations, register_engine_within,
};
use crate::page_templates::{self, MAX_PAGE_TEMPLATES, WIDE_NAME};
use crate::templates::{
    BASE_TEMPLATE, FORM_RESULT_TEMPLATE, HOME_TEMPLATE, NOT_FOUND_TEMPLATE, PAGE_WIDE_TEMPLATE,
    SEARCH_TEMPLATE, SINGLE_TEMPLATE,
};

/// The stage of loading a theme tree that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadStage {
    /// A text file is not UTF-8, or the `assets/` files break the asset rules or caps.
    Files,
    /// `theme.toml` is missing, does not parse, or declares something invalid (the id, a
    /// widget area key, an option, a page template name).
    Manifest,
    /// One of the four required templates is missing, a declared page template has no file,
    /// or a page template file is not declared.
    Templates,
    /// A template does not compile.
    Compile,
    /// A template reads a `theme_settings.<key>` the manifest does not declare.
    UndeclaredSettings,
    /// A template failed to render in one of the sample page shapes.
    SmokeRender,
}

/// Why a theme tree did not load, and where.
#[derive(Debug, Clone)]
pub(crate) struct LoadError {
    pub(crate) stage: LoadStage,
    /// The file the error is in, when known (`theme.toml`, `base.html`, `assets/…`).
    pub(crate) path: Option<String>,
    /// The 1-based line in `path`, when the template engine or the TOML parser gives one.
    pub(crate) line: Option<usize>,
    /// The whole message, as the registry logs it.
    pub(crate) message: String,
    /// Whether a smoke render was refused by the render budget the template spent (fuel, CPU
    /// time, output size) rather than failing on its own terms.
    pub(crate) budget: bool,
    /// Whether a smoke render kept failing on the host's account (it stalled, the render
    /// queue was full: [`super::host_retry`]) through every retry. Nothing is known against
    /// the tree then: it was not checked, and loading it again later may well succeed.
    /// `path` and `line` are `None`, as no file is at fault.
    pub(crate) host: bool,
}

impl LoadError {
    fn new(stage: LoadStage, path: Option<&str>, message: String) -> Self {
        Self {
            stage,
            path: path.map(str::to_owned),
            line: None,
            message,
            budget: false,
            host: false,
        }
    }

    fn at_line(mut self, line: Option<usize>) -> Self {
        self.line = line;
        self
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// A theme tree that loaded: its id, its validated sources, and the size of each smoke render.
pub(crate) struct Loaded {
    pub(crate) id: String,
    pub(crate) sources: ThemeSources,
    /// `(shape label, template, rendered bytes)` for every smoke render, the declared page
    /// templates and the optional `404.html` included.
    pub(crate) smoke_outputs: Vec<(String, String, usize)>,
}

/// The 1-based line of byte `offset` in `text` (an offset past the end counts as the last
/// line).
pub(crate) fn line_at(text: &str, offset: usize) -> usize {
    let end = offset.min(text.len());
    let end = (0..=end)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0);
    text[..end].matches('\n').count() + 1
}

/// The 1-based line of the first occurrence of the dotted name `name` in `text` (a whole
/// name: `theme_settings.accent` does not match inside `theme_settings.accent_color`), if any.
pub(crate) fn first_line_of_name(text: &str, name: &str) -> Option<usize> {
    let continues_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name)
        .find(|&(at, _)| {
            !text[at + name.len()..].starts_with(continues_name)
                && !text[..at].ends_with(continues_name)
        })
        .map(|(at, _)| line_at(text, at))
}

/// The 1-based line declaring page template `name` in `manifest`: its key inside the
/// `[page_templates]` table (bare or quoted), else the first line naming the table (a dotted
/// or inline declaration), so the same word elsewhere (`id = "chapter"`) is never pointed at.
fn page_template_line(manifest: &str, name: &str) -> Option<usize> {
    let mut in_table = false;
    for (index, line) in manifest.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('[') {
            // A header may end in a comment (`[page_templates] # offered in the editor`).
            let header = line.split('#').next().unwrap_or("").trim();
            in_table =
                header.trim_start_matches('[').trim_end_matches(']').trim() == "page_templates";
            continue;
        }
        if in_table {
            let key = line
                .split('=')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(['"', '\'']);
            if line.contains('=') && key == name {
                return Some(index + 1);
            }
        }
    }
    first_line_of_name(manifest, "page_templates")
}

/// The file and line a template-engine error points at, if it names them. A budget refusal or a
/// worker fault names the template being rendered, with no line.
pub(crate) fn engine_location(error: &ThemeError) -> (Option<String>, Option<usize>) {
    match error {
        ThemeError::Template(e) => (e.name().map(str::to_owned), e.line()),
        ThemeError::OutputTooLarge { template, .. }
        | ThemeError::OutOfFuel { template, .. }
        | ThemeError::Timeout { template, .. }
        | ThemeError::Stalled { template, .. }
        | ThemeError::WorkerPanicked { template }
        | ThemeError::Overloaded { template, .. } => (Some(template.clone()), None),
        ThemeError::Worker(_) => (None, None),
    }
}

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
    load_theme_detailed(files)
        .map(|loaded| (loaded.id, loaded.sources))
        .map_err(|e| e.message)
}

/// [`load_theme`], with the failure's stage, file and line, and the smoke renders' sizes.
pub(crate) fn load_theme_detailed(files: ThemeFiles) -> Result<Loaded, LoadError> {
    load_theme_detailed_within(files, SandboxLimits::default())
}

/// [`load_theme_detailed`], smoke-rendering under `limits` instead of the defaults every live
/// and preview render uses.
pub(crate) fn load_theme_detailed_within(
    files: ThemeFiles,
    limits: SandboxLimits,
) -> Result<Loaded, LoadError> {
    let tree_hash = super::stored::Tree::of_files(&files).hash();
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
                let text = String::from_utf8(bytes).map_err(|e| {
                    LoadError::new(
                        LoadStage::Files,
                        Some(&path),
                        format!("{path} is not valid UTF-8: {e}"),
                    )
                })?;
                texts.insert(path, text);
            }
        }
    }
    let text = texts.remove(MANIFEST).ok_or_else(|| {
        LoadError::new(
            LoadStage::Manifest,
            Some(MANIFEST),
            format!("the theme has no {MANIFEST}"),
        )
    })?;
    let manifest: ThemeManifest = toml::from_str(&text).map_err(|e| {
        LoadError::new(
            LoadStage::Manifest,
            Some(MANIFEST),
            format!("parsing {MANIFEST}: {e}"),
        )
        .at_line(e.span().map(|span| line_at(&text, span.start)))
    })?;
    let manifest_error =
        |message: String| LoadError::new(LoadStage::Manifest, Some(MANIFEST), message);

    let id = manifest.id.trim().to_owned();
    if !is_valid_plugin_id(&id) {
        return Err(manifest_error(format!(
            "invalid theme id {id:?} (expected a non-empty, dot-free ASCII id)"
        )));
    }
    let label = manifest
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.clone());

    // A `[menus]` table declares this theme's nav locations (key → human label); absent/empty
    // falls back to the default single `primary`. Sorted by key for the stable order the admin
    // assign UI lists them in.
    let locations = match manifest.menus {
        Some(map) if !map.is_empty() => map.into_iter().collect(),
        _ => default_locations(),
    };
    let widget_areas = widget_areas(manifest.widget_areas).map_err(manifest_error)?;
    let settings = ThemeSettings::from_manifest(manifest.settings).map_err(manifest_error)?;
    let declared = declared_page_templates(manifest.page_templates).map_err(manifest_error)?;
    let listing = ListingOptions::from_manifest(manifest.listing).map_err(manifest_error)?;
    let block_styles =
        crate::block_styles::from_manifest(manifest.block_styles).map_err(manifest_error)?;
    let font_sizes =
        crate::font_sizes::from_manifest(manifest.font_sizes).map_err(manifest_error)?;
    let colors = crate::colors::from_manifest(manifest.colors).map_err(manifest_error)?;
    let mut take = |file: &'static str| -> Result<String, LoadError> {
        texts.remove(file).ok_or_else(|| {
            LoadError::new(
                LoadStage::Templates,
                Some(file),
                format!("the theme has no {file}"),
            )
        })
    };
    let base = take(BASE_TEMPLATE)?;
    let single = take(SINGLE_TEMPLATE)?;
    let home = take(HOME_TEMPLATE)?;
    let page_wide = take(PAGE_WIDE_TEMPLATE)?;
    let page_templates = page_template_sources(declared, &text, &mut texts)?;
    let assets = ThemeAssets::from_files(asset_files).map_err(|e| {
        LoadError::new(
            LoadStage::Files,
            Some(ASSETS_DIR),
            format!("loading assets: {e}"),
        )
    })?;
    let sources = ThemeSources {
        label,
        base,
        single,
        home,
        page_wide,
        page_templates,
        block_styles,
        font_sizes,
        colors,
        not_found: texts.remove(NOT_FOUND_TEMPLATE),
        form_result: texts.remove(FORM_RESULT_TEMPLATE),
        search: texts.remove(SEARCH_TEMPLATE),
        locations,
        widget_areas,
        assets: Arc::new(assets),
        settings,
        listing,
        tree_hash: Some(tree_hash),
    };

    // registered ⇒ renderable: compile all four templates AND smoke-render each in EVERY
    // production shape a real request can hit ([`smoke_shapes`]), so a syntax error OR a
    // render-time-only fault (a bad `{% extends %}`, or an `{% include %}` of an unregistered
    // partial — resolved lazily at render, not by `add_template`) is caught HERE, never at a
    // later boot's `ThemeHandle::new` or on a live page. (The engine + contexts are
    // throwaway; only the validated sources are kept.)
    // `asset_url` is live here, so a template referencing an asset the theme does not ship
    // fails this smoke render and the theme is rejected at load, naming the missing path.
    // `theme_settings` holds the declared defaults, the values a fresh site renders with.
    let defaults = sources.settings.defaults();
    let engine = register_engine_within(&id, &sources, &defaults, limits).map_err(|e| {
        let (path, line) = engine_location(&e);
        let mut error = LoadError::new(
            LoadStage::Compile,
            path.as_deref(),
            format!("compiling templates: {e}"),
        );
        error.line = line;
        error
    })?;
    reject_undeclared_settings(&engine, &sources)?;
    let mut smoke_outputs = Vec::new();
    for shape in smoke_shapes() {
        // F10 (review finding C13): every probe context must match a shape production can
        // actually emit — `archive: Some` and `is_home: true` never coexist (`compose_archive`
        // always sets `is_home: false`; see `HomeCtx`'s own doc comment). A `debug_assert`
        // keeps this self-checking against a future probe shape that forgets it.
        debug_assert!(
            archive_and_is_home_pairing_is_valid(&shape.ctx),
            "a boot-probe context must never pair archive: Some with is_home: true — production \
             can never emit that combination"
        );
        let html = smoke_render(&engine, shape.template, &shape.ctx)?;
        smoke_outputs.push((
            shape.label.to_owned(),
            shape.template.to_owned(),
            html.len(),
        ));
    }
    // Each declared page template renders a Page, so it is smoke-rendered in a Page's shape
    // (with a body of several sections, which a template may split at its headings).
    let page_ctx = page_template_sample_context();
    for template in &sources.page_templates {
        let file = template.file();
        let html = smoke_render(&engine, &file, &page_ctx)?;
        smoke_outputs.push((format!("{} page template", template.name), file, html.len()));
    }
    // The optional `404.html`, when shipped, is held to the same `registered ⇒ renderable` bar
    // with the shape `render_not_found` produces, so a broken one rejects the theme at load
    // rather than turning every miss into core's fallback page.
    if engine.has_template(NOT_FOUND_TEMPLATE) {
        let html = smoke_render(&engine, NOT_FOUND_TEMPLATE, &not_found_sample_context())?;
        smoke_outputs.push((
            "not found".to_owned(),
            NOT_FOUND_TEMPLATE.to_owned(),
            html.len(),
        ));
    }
    // The optional `form.html` likewise, in an invalid result's shape (the fullest: it shows
    // the form again).
    if engine.has_template(FORM_RESULT_TEMPLATE) {
        let html = smoke_render(
            &engine,
            FORM_RESULT_TEMPLATE,
            &form_result_sample_context("invalid"),
        )?;
        smoke_outputs.push((
            "form result".to_owned(),
            FORM_RESULT_TEMPLATE.to_owned(),
            html.len(),
        ));
    }
    // The optional `search.html` likewise, with results and a pager.
    if engine.has_template(SEARCH_TEMPLATE) {
        let html = smoke_render(&engine, SEARCH_TEMPLATE, &search_sample_context())?;
        smoke_outputs.push((
            "search results".to_owned(),
            SEARCH_TEMPLATE.to_owned(),
            html.len(),
        ));
    }
    Ok(Loaded {
        id,
        sources,
        smoke_outputs,
    })
}

/// Render `template` with `ctx` for the boot probe, mapping a failure to a [`LoadError`] that
/// points at the template the engine blames (an error inside `base.html` while rendering
/// `single.html` names `base.html`), or at `template` when it names none.
///
/// A render the host fails (a stall, a full render queue) is tried again a bounded number of
/// times ([`super::host_retry`]); if the host still fails it, the error is a host failure
/// ([`LoadError::host`]) blaming no file, not a fault of the theme.
fn smoke_render(
    engine: &ThemeEngine,
    template: &str,
    ctx: &serde_json::Value,
) -> Result<String, LoadError> {
    retry_blocking(
        || engine.render(template, ctx),
        |outcome| outcome.as_ref().is_err_and(is_host_failure),
    )
    .map_err(|e| {
        if is_host_failure(&e) {
            return LoadError {
                stage: LoadStage::SmokeRender,
                path: None,
                line: None,
                budget: false,
                host: true,
                message: format!(
                    "rendering {template} failed on the server's account {HOST_ATTEMPTS} times \
                     in a row, so the theme could not be checked: {e}"
                ),
            };
        }
        let (path, line) = engine_location(&e);
        LoadError {
            stage: LoadStage::SmokeRender,
            path: Some(path.unwrap_or_else(|| template.to_owned())),
            line,
            budget: e.is_budget(),
            host: false,
            message: format!("rendering {template}: {e}"),
        }
    })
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

/// Reject a theme whose templates read a `theme_settings.<key>` its `[settings]` does not
/// declare: undeclared, it would render as nothing on every page, silently. Static, so only
/// `theme_settings.<key>` written out in a template is seen.
fn reject_undeclared_settings(
    engine: &ThemeEngine,
    sources: &ThemeSources,
) -> Result<(), LoadError> {
    for (name, source) in sources.template_sources() {
        let name = name.as_str();
        let Some(variables) = engine.referenced_variables(name) else {
            continue;
        };
        let missing = undeclared_references(&variables, &sources.settings);
        if let Some(first) = missing.first() {
            return Err(LoadError::new(
                LoadStage::UndeclaredSettings,
                Some(name),
                format!(
                    "{name} reads theme_settings.{} but theme.toml's [settings] does not declare it",
                    missing.join(", theme_settings.")
                ),
            )
            .at_line(first_line_of_name(&source, &format!("theme_settings.{first}"))));
        }
    }
    Ok(())
}

/// Validate a manifest's `[page_templates]` table into `(name, label)` pairs in name order. A
/// name must follow the page template grammar ([`page_templates::is_valid_name`]) and must not
/// be `wide`, the built-in Full width every theme already has; a blank label falls back to the
/// name. At most [`MAX_PAGE_TEMPLATES`] may be declared.
fn declared_page_templates(
    table: Option<BTreeMap<String, String>>,
) -> Result<Vec<(String, String)>, String> {
    let table = table.unwrap_or_default();
    if table.len() > MAX_PAGE_TEMPLATES {
        return Err(format!(
            "[page_templates] declares {} templates; a theme may declare at most \
             {MAX_PAGE_TEMPLATES}",
            table.len()
        ));
    }
    table
        .into_iter()
        .map(|(name, label)| {
            if name == WIDE_NAME {
                return Err(format!(
                    "[page_templates] declares {WIDE_NAME:?}, the built-in Full width template \
                     (page-wide.html) every theme has; remove it from [page_templates]"
                ));
            }
            if !page_templates::is_valid_name(&name) {
                return Err(format!(
                    "invalid page template name {name:?} in [page_templates] (expected \
                     lowercase letters and digits, runs joined by single hyphens, at most {} \
                     bytes)",
                    page_templates::MAX_NAME_BYTES
                ));
            }
            let label = label.trim();
            let label = if label.is_empty() {
                name.clone()
            } else {
                label.to_owned()
            };
            Ok((name, label))
        })
        .collect()
}

/// Take each declared page template's file (`page-<name>.html`) out of `texts`, refusing a
/// declared template with no file (blaming its line in `manifest`, the `theme.toml` text, as
/// there is no file to point at) and a page template file nothing declares (it would never be
/// rendered, silently).
fn page_template_sources(
    declared: Vec<(String, String)>,
    manifest: &str,
    texts: &mut BTreeMap<String, String>,
) -> Result<Vec<PageTemplateSource>, LoadError> {
    let mut out = Vec::with_capacity(declared.len());
    for (name, label) in declared {
        let file = page_templates::file_of(&name);
        let source = texts.remove(&file).ok_or_else(|| {
            LoadError::new(
                LoadStage::Templates,
                Some(MANIFEST),
                format!(
                    "theme.toml's [page_templates] declares {name:?}, but the theme has no {file}"
                ),
            )
            .at_line(page_template_line(manifest, &name))
        })?;
        out.push(PageTemplateSource {
            name,
            label,
            source,
        });
    }
    if let Some(stray) = texts.keys().find(|path| is_page_template_file(path)) {
        let name = page_templates::name_of_file(stray).unwrap_or_default();
        return Err(LoadError::new(
            LoadStage::Templates,
            Some(stray),
            format!(
                "{stray} is not declared: add `{name} = \"<label>\"` to theme.toml's \
                 [page_templates], or remove the file"
            ),
        ));
    }
    Ok(out)
}
