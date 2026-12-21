//! The public **theme registry**: the set of themes available to frame the site, built once
//! at boot. Exactly one theme is baked in — the built-in "letterpress" default (its sources
//! are the [`crate::templates`] consts); every other theme is DATA, discovered at runtime by
//! [`ThemeRegistry::load_dir`] from a themes directory (mirroring how the plugin host scans
//! `plugins/dist/<id>/`). A theme on disk is a folder holding a `theme.toml` manifest
//! (`id` + optional `name`), the four canonical template files
//! `base.html` / `single.html` / `home.html` / `page-wide.html`, and optionally `404.html`
//! (the not-found page; a theme without one gets core's minimal fallback — see
//! [`crate::render_not_found`]), optionally `form.html` (a form's result page; likewise, see
//! [`crate::render_form_result`]), and optionally an `assets/` folder of static files served at
//! a cache-busting URL (see [`assets`]; templates reach them with `asset_url("css/site.css")`).
//! The manifest may also declare the theme's own options (`[settings]`, see [`settings`]),
//! which templates read as `theme_settings.<key>`, and how its listings present their rows
//! (`[listing]`, see [`listing`]: the length of a row's derived excerpt, and whether rows
//! show terms).
//!
//! The manifest may also declare page templates of its own (`[page_templates]`, see
//! [`crate::page_templates`]): each is one more template file `page-<name>.html`, which a Page
//! may choose instead of `single.html`.
//!
//! The template NAMES ([`crate::templates`], [`crate::page_templates`]) and the render
//! context (`SingleCtx`/`HomeCtx`/`SiteCtx` in [`crate::content`]) are SHARED across every
//! theme; only the SOURCES registered under those names differ. Because a page's cached
//! envelope stores only the theme-agnostic body HTML (chrome is composed live at request
//! time), switching theme evicts **nothing** — the next request frames the same body with the
//! new theme. A theme restyles the fixed slots (plus the optional `404.html`) and adds the
//! page templates it declares; it cannot add partials.
//!
//! Loading is deliberately strict so a broken disk theme can never brick a later boot or 500
//! every page: [`ThemeRegistry::load_dir`] compiles AND smoke-renders each candidate before
//! admitting it, so **registered ⇒ renderable**. A themes-dir problem never fails boot — the
//! built-in default is always present and is the fallback [`ThemeRegistry::build`] resolves an
//! unknown id to.
//!
//! The registry is a VALUE: in production it is built once at boot; with theme development
//! mode on (`--theme-dev`, see [`watch`]) a fresh one is scanned after every edit under the
//! themes dir ([`ThemeRegistry::reload`]) and swapped into the live [`ThemeHandle`], keeping
//! the last good version of any theme whose edit no longer loads. A theme is fully described
//! by its in-memory [`ThemeSources`] (templates, manifest data and asset bytes), built by one
//! loader from a [`ThemeFiles`] tree: a folder is read into a tree first, and an in-memory
//! tree (a stored revision) is registered with [`ThemeRegistry::insert_files`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferropress_render_form::{Choice, DEFAULT_THEME};
use ferropress_theme::{SandboxLimits, ThemeEngine, ThemeError};
use serde::Deserialize;
use serde_json::Map;

use self::assets::ThemeAssets;
use self::files::{MANIFEST, ThemeFiles};
use self::listing::ListingOptions;
use self::settings::{THEME_SETTINGS_GLOBAL, ThemeSettings};
use crate::block_styles::{self, BlockStyleOption};
use crate::colors::{self, ColorOption};
use crate::font_sizes::{self, FontSizeOption};
use crate::page_templates::{self, PageTemplateOption};
use crate::templates::{
    BASE_SRC, BASE_TEMPLATE, FORM_RESULT_SRC, FORM_RESULT_TEMPLATE, HOME_SRC, HOME_TEMPLATE,
    NOT_FOUND_SRC, NOT_FOUND_TEMPLATE, PAGE_WIDE_SRC, PAGE_WIDE_TEMPLATE, SEARCH_SRC,
    SEARCH_TEMPLATE, SINGLE_SRC, SINGLE_TEMPLATE,
};

use self::load::load_theme;
#[cfg(test)]
pub(crate) use self::samples::sample_context;
pub(crate) use self::samples::{
    FORM_RESULT_SAMPLE_FORM, FORM_RESULT_SAMPLE_MESSAGE, SEARCH_SAMPLE_AUTHOR, SEARCH_SAMPLE_QUERY,
    SEARCH_SAMPLE_RESULTS, SEARCH_SAMPLE_TERMS, form_result_sample_context,
    not_found_sample_context, search_sample_context,
};

/// Load and validate the theme in `folder` exactly as [`ThemeRegistry::load_dir`] does, for the
/// contract checker: `Err` with the reason the registry would log when it skips the theme.
#[cfg(test)]
pub(crate) fn check_theme_folder(folder: &Path) -> Result<(), String> {
    ThemeFiles::read_dir(folder)
        .and_then(load_theme)
        .map(|_| ())
}

/// A theme's human label + its template sources + the nav locations it declares. A
/// theme is fully described by these (the template NAMES + the render-context contract are
/// shared across all themes).
#[derive(Clone)]
struct ThemeSources {
    /// Human label shown in the Appearance picker.
    label: String,
    base: String,
    single: String,
    home: String,
    page_wide: String,
    /// The page templates the theme declares (`[page_templates]`), in name order.
    page_templates: Vec<PageTemplateSource>,
    /// The block styles the theme declares (`[block_styles]`), in name order.
    block_styles: Vec<BlockStyleOption>,
    /// The font sizes the theme declares (`[[font_sizes]]`), in the order written.
    font_sizes: Vec<FontSizeOption>,
    /// The text colours the theme declares (`[[colors]]`), in the order written.
    colors: Vec<ColorOption>,
    /// The OPTIONAL not-found template (`404.html`). `None` when a disk theme ships none; the
    /// 404 path then serves core's minimal fallback page instead of erroring.
    not_found: Option<String>,
    /// The OPTIONAL form result template (`form.html`). `None` when a disk theme ships none;
    /// a form's result page then serves core's fallback page.
    form_result: Option<String>,
    /// The OPTIONAL search results template (`search.html`). `None` when a disk theme ships
    /// none; `/?s=` then serves core's fallback results page.
    search: Option<String>,
    /// The nav locations this theme renders, `(key, human label)` in stable key order — the
    /// admin's *assign a menu to a location* surface reads these. A theme that declares none
    /// gets the default single `primary` location (every theme has a masthead). Purely an
    /// admin-facing catalogue: the render path reads `nav.<key>` straight from the ctx, so an
    /// undeclared-but-assigned location still renders (and a declared-but-unassigned one falls
    /// back), the same permissive contract WordPress uses.
    locations: Vec<(String, String)>,
    /// The widget areas this theme renders, `(key, human label)` in stable key order — the
    /// admin Widgets screen's area picker reads these. Unlike nav locations there is no
    /// default: a theme renders widget areas only if it says so. Like locations, this is an
    /// admin-facing catalogue: the render path hands the theme every area's widgets
    /// (`widgets.<key>`), so the theme decides what it shows.
    widget_areas: Vec<(String, String)>,
    /// The theme's static assets (`assets/`), shared so a registry reload that keeps this
    /// theme does not copy its bytes.
    assets: Arc<ThemeAssets>,
    /// The options the theme declares (`[settings]`), which templates read as
    /// `theme_settings.<key>`.
    settings: ThemeSettings,
    /// How the theme's listings present their rows (`[listing]`): the derived excerpt's
    /// length, carried on every engine built from these sources, and whether rows show terms,
    /// which the contract check reads.
    listing: ListingOptions,
    /// The tree hash of the files these sources were loaded from (section 2.1 of the
    /// theme-editing design), so a stored live revision whose tree equals a theme's folder is
    /// served from the folder already loaded. `None` for the built-in, which has no files.
    tree_hash: Option<String>,
}

/// One page template a theme declares: its name (`chapter`), its label (`Chapter`) and the
/// source of its file (`page-chapter.html`).
#[derive(Clone)]
struct PageTemplateSource {
    name: String,
    label: String,
    /// How many of the site's newest posts the template lists as `recent_posts`, when its
    /// manifest entry opts in (`recent_posts = 5`); `None` lists none.
    recent_posts: Option<usize>,
    source: String,
}

impl PageTemplateSource {
    /// The template's file name, the name it is registered under.
    fn file(&self) -> String {
        page_templates::file_of(&self.name)
    }
}

impl ThemeSources {
    /// The theme's template sources as `(template name, source)`: the fixed slots, the
    /// declared page templates, then the optional `404.html` when shipped.
    fn template_sources(&self) -> Vec<(String, String)> {
        let mut out = vec![
            (BASE_TEMPLATE.to_owned(), self.base.clone()),
            (SINGLE_TEMPLATE.to_owned(), self.single.clone()),
            (HOME_TEMPLATE.to_owned(), self.home.clone()),
            (PAGE_WIDE_TEMPLATE.to_owned(), self.page_wide.clone()),
        ];
        out.extend(
            self.page_templates
                .iter()
                .map(|t| (t.file(), t.source.clone())),
        );
        if let Some(nf) = &self.not_found {
            out.push((NOT_FOUND_TEMPLATE.to_owned(), nf.clone()));
        }
        if let Some(form) = &self.form_result {
            out.push((FORM_RESULT_TEMPLATE.to_owned(), form.clone()));
        }
        if let Some(search) = &self.search {
            out.push((SEARCH_TEMPLATE.to_owned(), search.clone()));
        }
        out
    }

    /// The declared page templates that list recent posts, `(name, count)`.
    fn recent_posts_templates(&self) -> Vec<(String, usize)> {
        self.page_templates
            .iter()
            .filter_map(|t| Some((t.name.clone(), t.recent_posts?)))
            .collect()
    }

    /// The page templates the theme declares, `(name, label)`.
    fn declared_page_templates(&self) -> Vec<(String, String)> {
        self.page_templates
            .iter()
            .map(|t| (t.name.clone(), t.label.clone()))
            .collect()
    }
}

/// The default nav location every theme has when its manifest declares no `[menus]` — a
/// single primary (masthead) menu.
fn default_locations() -> Vec<(String, String)> {
    vec![("primary".to_owned(), "Primary Navigation".to_owned())]
}

/// A disk theme's `theme.toml` manifest (mirrors the plugin host's `plugin.toml`).
#[derive(Debug, Deserialize)]
struct ThemeManifest {
    /// The theme id — the stored `appearance.theme` value + the picker option value. Must be
    /// a dot-free ASCII id (reuses the plugin-id charset), since it flows into an
    /// `<option value>`, a stored `Setting` string, and a registry key.
    id: String,
    /// Human label; defaults to the id when absent/blank.
    name: Option<String>,
    /// The nav locations the theme renders, as a `[menus]` table of `key = "Human Label"`.
    /// Absent/empty → the default single `primary` location.
    menus: Option<BTreeMap<String, String>>,
    /// The widget areas the theme renders, as a `[widget_areas]` table of
    /// `key = "Human Label"`. Absent/empty → none. Keys use the area-key charset (ASCII
    /// letters, digits, `-`, `_`; no leading `_`, which is reserved for system areas). A
    /// template reaches a key with a `-` by subscript: `widgets["below-post"]`.
    widget_areas: Option<BTreeMap<String, String>>,
    /// The theme's own options, as a `[settings]` table of `[settings.<key>]` sub-tables
    /// (see [`settings`]). Absent → none.
    settings: Option<settings::RawSettings>,
    /// The page templates the theme adds, as a `[page_templates]` table of
    /// `name = "Human Label"` or `name = { label = "Human Label", recent_posts = 5 }`; each
    /// needs its file `page-<name>.html` (see [`crate::page_templates`] and
    /// [`page_template_load`]). Absent → only the built-in Default and Full width.
    page_templates: Option<BTreeMap<String, toml::Value>>,
    /// The block styles the theme declares, as `[block_styles.<name>]` tables (see
    /// [`crate::block_styles`]). Absent → none.
    block_styles: Option<BTreeMap<String, block_styles::RawBlockStyle>>,
    /// The font sizes the theme declares, as `[[font_sizes]]` tables (see
    /// [`crate::font_sizes`]). Absent → none.
    font_sizes: Option<Vec<font_sizes::RawFontSize>>,
    /// The text colours the theme declares, as `[[colors]]` tables (see
    /// [`crate::colors`]). Absent → none.
    colors: Option<Vec<colors::RawColor>>,
    /// How the theme's listings present their rows, as a `[listing]` table (see [`listing`]).
    /// Absent → the defaults.
    listing: Option<listing::RawListing>,
}

/// The built-in theme's sources — the "Composing Room" letterpress (the [`crate::templates`]
/// consts). Seeded under [`DEFAULT_THEME`] so it is the single source of truth for the
/// default id shared with `ferropress_render_form`.
fn builtin_sources() -> ThemeSources {
    ThemeSources {
        label: "Composing Room \u{2014} letterpress".to_owned(),
        base: BASE_SRC.to_owned(),
        single: SINGLE_SRC.to_owned(),
        home: HOME_SRC.to_owned(),
        page_wide: PAGE_WIDE_SRC.to_owned(),
        // The built-in offers only the Default and Full width every theme has.
        page_templates: Vec::new(),
        // The built-in's stylesheet draws no block styles.
        block_styles: Vec::new(),
        font_sizes: Vec::new(),
        colors: Vec::new(),
        not_found: Some(NOT_FOUND_SRC.to_owned()),
        form_result: Some(FORM_RESULT_SRC.to_owned()),
        search: Some(SEARCH_SRC.to_owned()),
        // The built-in renders a masthead (`primary`) + a colophon footer (`footer`).
        locations: vec![
            ("primary".to_owned(), "Primary Navigation".to_owned()),
            ("footer".to_owned(), "Footer Navigation".to_owned()),
        ],
        // A sidebar rail beside the reading column + a row above the colophon.
        widget_areas: vec![
            ("footer".to_owned(), "Footer".to_owned()),
            ("sidebar".to_owned(), "Sidebar".to_owned()),
        ],
        // The built-in inlines its stylesheet and scripts.
        assets: Arc::new(ThemeAssets::empty()),
        // The built-in has no options.
        settings: ThemeSettings::default(),
        // The built-in's galley shows excerpts at the default length.
        listing: ListingOptions::default(),
        tree_hash: None,
    }
}

/// The set of themes available to frame the site: the always-present built-in default plus any
/// discovered on disk. Immutable once built; theme development mode replaces it wholesale with
/// a [`reload`](Self::reload)ed one. Held (behind an `Arc`) by [`ThemeHandle`], which builds
/// engines from it.
pub struct ThemeRegistry {
    /// id -> sources. Always contains [`DEFAULT_THEME`] (the built-in). A `BTreeMap` gives the
    /// stable alphabetical order [`choices`](Self::choices) promises.
    themes: BTreeMap<String, ThemeSources>,
    /// theme folder -> the id it registered under, for every disk theme. A reload keys "the
    /// last good version" by folder, since a broken edit may leave no readable id.
    origins: BTreeMap<PathBuf, String>,
    /// id -> the fallback revision's sources, for a theme served from a stored live revision
    /// that has one (theme-editing design, section 4.4; see [`live`]). Empty for a registry
    /// straight from the themes dir.
    fallbacks: BTreeMap<String, ThemeSources>,
    /// The theme folders whose files the server failed to check: their smoke renders failed
    /// on the host's account through every retry ([`host_retry`]). Nothing is known against
    /// them, so they are scanned again ([`ThemeHandle::retry_host_failed_folders`]) until they
    /// load or fail on their own account. Such a folder serves its last good version if it
    /// had one, and is not registered otherwise.
    host_failed: BTreeSet<PathBuf>,
}

impl ThemeRegistry {
    /// A registry with ONLY the built-in default theme — the test / pre-settings seam (and what
    /// [`crate::content::default_theme_handle`] uses). Production boots via [`load_dir`](Self::load_dir).
    pub fn builtin() -> Self {
        let mut themes = BTreeMap::new();
        themes.insert(DEFAULT_THEME.to_owned(), builtin_sources());
        Self {
            themes,
            origins: BTreeMap::new(),
            fallbacks: BTreeMap::new(),
            host_failed: BTreeSet::new(),
        }
    }

    /// Scan `dir` for on-disk themes and register the ones that load cleanly, on top of the
    /// always-present built-in default. INFALLIBLE — a themes-dir problem must never fail boot:
    /// a missing dir logs and yields the built-in only; an unreadable dir warns and yields the
    /// built-in only; a single bad theme is skip+logged so it can't stop the others. Only
    /// themes that parse, carry all four templates, AND compile+smoke-render are admitted
    /// (registered ⇒ renderable), so a later `build` of any registered id cannot fail.
    ///
    /// Directory entries are sorted before scanning, so disk-vs-disk id collisions resolve
    /// deterministically (first wins) and the built-in (seeded first) is un-shadowable — the
    /// same unified "id already present → skip + warn" rule covers both.
    ///
    /// A folder the server failed to check (its smoke renders stalled, or the render queue
    /// was full, through every retry) is skipped too, but kept in
    /// [`host_failed_folders`](Self::host_failed_folders) for a later scan to try again.
    pub fn load_dir(dir: &Path) -> Self {
        Self::scan(dir, None, SandboxLimits::default())
    }

    /// [`load_dir`](Self::load_dir), smoke-rendering under `limits` (a zero wall-clock limit
    /// stalls every render).
    #[cfg(test)]
    pub(crate) fn load_dir_within(dir: &Path, limits: SandboxLimits) -> Self {
        Self::scan(dir, None, limits)
    }

    /// Re-scan `dir` after an edit, keeping the LAST GOOD version of every theme that no longer
    /// loads: a theme folder that loaded before but now fails (a template syntax error, a
    /// half-saved manifest, a missing asset) keeps serving its previous sources, and the error
    /// is logged. A folder whose `theme.toml` is gone is a removed theme; a new folder that
    /// fails is skipped, exactly as at boot. Like [`load_dir`](Self::load_dir), infallible.
    pub fn reload(&self, dir: &Path) -> Self {
        self.reload_within(dir, SandboxLimits::default())
    }

    /// [`reload`](Self::reload), smoke-rendering under `limits`.
    pub(crate) fn reload_within(&self, dir: &Path, limits: SandboxLimits) -> Self {
        Self::scan(dir, Some(self), limits)
    }

    /// The theme folders the server failed to check at the last scan (see
    /// [`load_dir`](Self::load_dir)), in folder order.
    pub fn host_failed_folders(&self) -> impl Iterator<Item = &Path> {
        self.host_failed.iter().map(PathBuf::as_path)
    }

    /// The scan behind [`load_dir`](Self::load_dir) and [`reload`](Self::reload), smoke-
    /// rendering under `limits`; `previous` supplies the last good version of a theme whose
    /// folder now fails to load.
    fn scan(dir: &Path, previous: Option<&ThemeRegistry>, limits: SandboxLimits) -> Self {
        let mut registry = Self::builtin();

        if !dir.is_dir() {
            tracing::info!(dir = %dir.display(), "no themes dir; using the built-in theme only");
            return registry;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "reading themes dir; using the built-in theme only");
                return registry;
            }
        };

        // Sort for deterministic precedence + the stable order `choices()` promises.
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();

        for sub in subdirs {
            if !sub.join(MANIFEST).exists() {
                continue;
            }
            let loaded = ThemeFiles::read_dir(&sub).and_then(|files| {
                load::load_theme_detailed_within(files, limits.clone()).map_err(|e| {
                    if e.host {
                        registry.host_failed.insert(sub.clone());
                    }
                    e.message
                })
            });
            let (id, sources) = match loaded.map(|l| (l.id, l.sources)) {
                Ok(loaded) => loaded,
                Err(e) => match previous.and_then(|p| p.last_good(&sub)) {
                    Some(last_good) => {
                        tracing::error!(dir = %sub.display(), error = %e, "theme edit does not load; keeping its last good version");
                        last_good
                    }
                    None => {
                        tracing::error!(dir = %sub.display(), error = %e, "skipping theme");
                        continue;
                    }
                },
            };
            // Unified collision rule: the built-in (seeded first) and any earlier disk
            // theme win. A disk theme claiming "letterpress" is thus ignored here.
            if registry.themes.contains_key(&id) {
                tracing::warn!(id = %id, dir = %sub.display(), "theme id already registered; skipping");
                continue;
            }
            tracing::info!(id = %id, dir = %sub.display(), "loaded theme");
            registry.origins.insert(sub, id.clone());
            registry.themes.insert(id, sources);
        }
        registry
    }

    /// Load the in-memory theme tree `files` (a stored revision's tree, say) through the same
    /// validating loader as a folder, and register it. Returns the id it registered under.
    ///
    /// Refused, leaving the registry unchanged, when the tree does not load (the loader's
    /// error) or its id is already registered: the same "first wins" rule as a folder scan, so
    /// the built-in can never be shadowed and a tree never silently replaces another theme.
    ///
    /// A [`reload`](Self::reload) rebuilds the registry from the themes dir alone, so it does
    /// not carry an inserted tree over: whoever inserts trees inserts them again into the
    /// reloaded registry.
    pub fn insert_files(&mut self, files: ThemeFiles) -> Result<String, String> {
        let (id, sources) = load_theme(files)?;
        if self.themes.contains_key(&id) {
            return Err(format!("theme id {id:?} is already registered"));
        }
        self.themes.insert(id.clone(), sources);
        Ok(id)
    }

    /// The id + sources the theme folder `dir` registered in this registry, if it did.
    fn last_good(&self, dir: &Path) -> Option<(String, ThemeSources)> {
        let id = self.origins.get(dir)?;
        let sources = self.themes.get(id)?;
        Some((id.clone(), sources.clone()))
    }

    /// Build a [`ThemeEngine`] for `id`, its four templates registered under the canonical
    /// names. An unknown/stale id resolves to the built-in default (always seeded), so a
    /// misspelled or removed `appearance.theme` degrades to the default rather than erroring.
    /// In practice infallible (only compilable themes are registered), but returns `Result`
    /// because template registration is fallible in principle.
    pub fn build(&self, id: &str) -> Result<ThemeEngine, ThemeError> {
        self.build_with(id, &Map::new())
    }

    /// [`build`](Self::build), with `theme_settings` resolved from `stored` (every `theme.*`
    /// `Setting` row, full key → value; see [`ThemeSettings::resolve`]) instead of the
    /// declared defaults alone.
    pub fn build_with(
        &self,
        id: &str,
        stored: &Map<String, serde_json::Value>,
    ) -> Result<ThemeEngine, ThemeError> {
        let (resolved, sources) = self.resolve(id);
        register_engine(
            resolved,
            sources,
            &sources.settings.resolve(resolved, stored),
        )
    }

    /// The options theme `id` declares, if `id` is a registered theme. Unlike
    /// [`build`](Self::build) there is no fallback to the default: options belong to one
    /// named theme.
    pub fn settings(&self, id: &str) -> Option<&ThemeSettings> {
        self.themes.get(id).map(|s| &s.settings)
    }

    /// The id [`build`](Self::build) renders for the requested `id`: `id` itself when it is
    /// registered, else the built-in default.
    pub fn rendered_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.resolve(id).0
    }

    /// The asset at `path` of the REGISTERED theme `id`, with that theme's current asset
    /// version, for the asset route. Every registered theme's assets are served, not only the
    /// active one's: they are public files (as WordPress serves every installed theme's), and
    /// a page rendered just before a theme switch still gets its stylesheet. An unknown id is
    /// `None`: unlike [`build`](Self::build), assets never fall back to the default theme.
    pub fn asset(&self, id: &str, path: &str) -> Option<(String, assets::ThemeAsset)> {
        let sources = self.themes.get(id)?;
        let asset = sources.assets.get(path)?.clone();
        Some((sources.assets.version().to_owned(), asset))
    }

    /// Whether `id` is a registered theme (the built-in default included). Unlike
    /// [`build`](Self::build), no fallback: an unknown id is `false`.
    pub fn is_registered(&self, id: &str) -> bool {
        self.themes.contains_key(id)
    }

    /// Every asset path theme `id` ships (tests compare two registries' assets with it).
    #[cfg(test)]
    pub(crate) fn asset_paths(&self, id: &str) -> Vec<String> {
        self.themes
            .get(id)
            .map(|s| s.assets.paths().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// The nav locations the theme `id` declares (`(key, label)`), for the admin's assign UI.
    /// Resolves the id the SAME way [`build`](Self::build) does (an unknown/stale id falls back
    /// to the default), so the locations offered always match the theme actually rendered.
    pub fn locations(&self, id: &str) -> Vec<(String, String)> {
        self.resolve(id).1.locations.clone()
    }

    /// The widget areas the theme `id` declares (`(key, label)`), resolved like
    /// [`locations`](Self::locations).
    pub fn widget_areas(&self, id: &str) -> Vec<(String, String)> {
        self.resolve(id).1.widget_areas.clone()
    }

    /// The page templates the theme `id` offers (Default, Full width, then its own), resolved
    /// like [`locations`](Self::locations), so the choices match the theme actually rendered.
    pub fn page_templates(&self, id: &str) -> Vec<PageTemplateOption> {
        page_templates::offered(&self.resolve(id).1.declared_page_templates())
    }

    /// The block styles the theme `id` declares, resolved like
    /// [`locations`](Self::locations).
    pub fn block_styles(&self, id: &str) -> Vec<BlockStyleOption> {
        self.resolve(id).1.block_styles.clone()
    }

    /// The font sizes the theme `id` declares, resolved like
    /// [`locations`](Self::locations).
    pub fn font_sizes(&self, id: &str) -> Vec<FontSizeOption> {
        self.resolve(id).1.font_sizes.clone()
    }

    /// The text colours the theme `id` declares, resolved like
    /// [`locations`](Self::locations).
    pub fn colors(&self, id: &str) -> Vec<ColorOption> {
        self.resolve(id).1.colors.clone()
    }

    /// The sources for `id`, falling back to the always-seeded built-in default for an
    /// unknown/stale id (so a misspelled/removed `appearance.theme` degrades to the default
    /// rather than erroring). The single fallback rule shared by [`build`](Self::build) and
    /// [`locations`](Self::locations). Returns the id actually resolved alongside, since asset
    /// URLs are built from it.
    fn resolve<'a>(&'a self, id: &'a str) -> (&'a str, &'a ThemeSources) {
        match self.themes.get(id) {
            Some(sources) => (id, sources),
            None => (
                DEFAULT_THEME,
                self.themes
                    .get(DEFAULT_THEME)
                    .expect("the built-in default theme is always seeded"),
            ),
        }
    }

    /// The selectable themes as picker choices — the built-in default first, then the rest in
    /// alphabetical id order (the `BTreeMap`'s order).
    pub fn choices(&self) -> Vec<Choice> {
        let mut choices = Vec::with_capacity(self.themes.len());
        if let Some(src) = self.themes.get(DEFAULT_THEME) {
            choices.push(Choice {
                value: DEFAULT_THEME.to_owned(),
                label: src.label.clone(),
            });
        }
        for (id, src) in &self.themes {
            if id != DEFAULT_THEME {
                choices.push(Choice {
                    value: id.clone(),
                    label: src.label.clone(),
                });
            }
        }
        choices
    }
}

/// Register a theme's four sources (plus its declared page templates and its optional
/// `404.html`) into a fresh sandboxed
/// [`ThemeEngine`] under the canonical template names, with `asset_url` resolving to theme
/// `id`'s asset URLs and the `theme_settings` global holding `values` (the theme's resolved
/// options), under the default [`SandboxLimits`] render budget. Fails only if a source does not
/// compile (MiniJinja parse error).
fn register_engine(
    id: &str,
    sources: &ThemeSources,
    values: &Map<String, serde_json::Value>,
) -> Result<ThemeEngine, ThemeError> {
    register_engine_within(id, sources, values, SandboxLimits::default())
}

/// [`register_engine`] under explicit sandbox `limits` instead of the defaults every live and
/// preview render uses.
fn register_engine_within(
    id: &str,
    sources: &ThemeSources,
    values: &Map<String, serde_json::Value>,
    limits: SandboxLimits,
) -> Result<ThemeEngine, ThemeError> {
    let mut theme = ThemeEngine::new(limits);
    theme.set_asset_urls(sources.assets.url_map(id));
    theme.set_global(THEME_SETTINGS_GLOBAL, values);
    theme.set_listing_excerpt_chars(sources.listing.excerpt_chars);
    theme.add_template(BASE_TEMPLATE.to_owned(), sources.base.clone())?;
    theme.add_template(SINGLE_TEMPLATE.to_owned(), sources.single.clone())?;
    theme.add_template(HOME_TEMPLATE.to_owned(), sources.home.clone())?;
    theme.add_template(PAGE_WIDE_TEMPLATE.to_owned(), sources.page_wide.clone())?;
    for template in &sources.page_templates {
        theme.add_template(template.file(), template.source.clone())?;
        if let Some(count) = template.recent_posts {
            theme.set_recent_posts(template.file(), count);
        }
    }
    if let Some(not_found) = &sources.not_found {
        theme.add_template(NOT_FOUND_TEMPLATE.to_owned(), not_found.clone())?;
    }
    if let Some(form_result) = &sources.form_result {
        theme.add_template(FORM_RESULT_TEMPLATE.to_owned(), form_result.clone())?;
    }
    if let Some(search) = &sources.search {
        theme.add_template(SEARCH_TEMPLATE.to_owned(), search.clone())?;
    }
    Ok(theme)
}

/// The engine for the theme tree `files`, loaded with the default limits and then built to
/// render under `limits` with no option values set (for tests that render a real theme under
/// other limits, a stalling one say).
#[cfg(test)]
pub(crate) fn engine_within(files: files::ThemeFiles, limits: SandboxLimits) -> ThemeEngine {
    let loaded = load::load_theme_detailed(files).expect("the theme loads");
    register_engine_within(&loaded.id, &loaded.sources, &Map::new(), limits)
        .expect("the theme compiles")
}

pub mod archive;
pub mod assets;
pub mod builtin_files;
pub mod contract;
pub mod files;
pub mod gate;
mod handle;
pub(crate) mod host_retry;
mod listing;
pub mod live;
mod load;
mod page_template_load;
pub mod preview;
pub mod recheck;
mod samples;
pub mod settings;
pub mod stored;
pub mod watch;

pub use self::handle::ThemeHandle;
#[cfg(test)]
mod asset_tests;
#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod comments_open_tests;
#[cfg(test)]
mod files_tests;
#[cfg(test)]
mod host_failed_tests;
#[cfg(test)]
mod page_template_tests;
#[cfg(test)]
mod recent_posts_tests;
#[cfg(test)]
mod reload_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod tests;
