//! The public **theme registry**: the set of themes available to frame the site, built once
//! at boot. Exactly one theme is baked in — the built-in "letterpress" default (its sources
//! are the [`crate::templates`] consts); every other theme is DATA, discovered at runtime by
//! [`ThemeRegistry::load_dir`] from a themes directory (mirroring how the plugin host scans
//! `plugins/dist/<id>/`). A theme on disk is a folder holding a `theme.toml` manifest
//! (`id` + optional `name`), the four canonical template files
//! `base.html` / `single.html` / `home.html` / `page-wide.html`, and optionally `404.html`
//! (the not-found page; a theme without one gets core's minimal fallback — see
//! [`crate::render_not_found`]).
//!
//! The template NAMES + the page-template mapping ([`crate::templates`]) and the render
//! context (`SingleCtx`/`HomeCtx`/`SiteCtx` in [`crate::content`]) are SHARED across every
//! theme; only the SOURCES registered under those names differ. Because a page's cached
//! envelope stores only the theme-agnostic body HTML (chrome is composed live at request
//! time), switching theme evicts **nothing** — the next request frames the same body with the
//! new theme. A v1 theme restyles that fixed set of four slots (plus the optional `404.html`);
//! it cannot add partials or new page-template slots (those still require a core change to
//! [`crate::templates`]).
//!
//! Loading is deliberately strict so a broken disk theme can never brick a later boot or 500
//! every page: [`ThemeRegistry::load_dir`] compiles AND smoke-renders each candidate before
//! admitting it, so **registered ⇒ renderable**. A themes-dir problem never fails boot — the
//! built-in default is always present and is the fallback [`ThemeRegistry::build`] resolves an
//! unknown id to.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferropress_render_form::{Choice, DEFAULT_THEME};
use ferropress_theme::{SandboxLimits, ThemeEngine, ThemeError};
use parking_lot::RwLock;
use serde::Deserialize;

use crate::templates::{
    BASE_SRC, BASE_TEMPLATE, HOME_SRC, HOME_TEMPLATE, NOT_FOUND_SRC, NOT_FOUND_TEMPLATE,
    PAGE_WIDE_SRC, PAGE_WIDE_TEMPLATE, SINGLE_SRC, SINGLE_TEMPLATE,
};

use self::load::load_theme;
#[cfg(test)]
pub(crate) use self::load::{not_found_sample_context, sample_context};

/// A theme's human label + its four template sources + the nav locations it declares. A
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
    /// The OPTIONAL not-found template (`404.html`). `None` when a disk theme ships none; the
    /// 404 path then serves core's minimal fallback page instead of erroring.
    not_found: Option<String>,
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
        not_found: Some(NOT_FOUND_SRC.to_owned()),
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
    }
}

/// The set of themes available to frame the site: the always-present built-in default plus any
/// discovered on disk. Built once at boot and thereafter immutable (folder additions/edits need
/// a restart). Held (behind an `Arc`) by [`ThemeHandle`], which builds engines from it.
pub struct ThemeRegistry {
    /// id -> sources. Always contains [`DEFAULT_THEME`] (the built-in). A `BTreeMap` gives the
    /// stable alphabetical order [`choices`](Self::choices) promises.
    themes: BTreeMap<String, ThemeSources>,
}

impl ThemeRegistry {
    /// A registry with ONLY the built-in default theme — the test / pre-settings seam (and what
    /// [`crate::content::default_theme_handle`] uses). Production boots via [`load_dir`](Self::load_dir).
    pub fn builtin() -> Self {
        let mut themes = BTreeMap::new();
        themes.insert(DEFAULT_THEME.to_owned(), builtin_sources());
        Self { themes }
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
    pub fn load_dir(dir: &Path) -> Self {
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
            let manifest_path = sub.join("theme.toml");
            if !manifest_path.exists() {
                continue;
            }
            match load_theme(&sub, &manifest_path) {
                Ok((id, sources)) => {
                    // Unified collision rule: the built-in (seeded first) and any earlier disk
                    // theme win. A disk theme claiming "letterpress" is thus ignored here.
                    if registry.themes.contains_key(&id) {
                        tracing::warn!(id = %id, dir = %sub.display(), "theme id already registered; skipping");
                        continue;
                    }
                    tracing::info!(id = %id, dir = %sub.display(), "loaded theme");
                    registry.themes.insert(id, sources);
                }
                Err(e) => tracing::error!(dir = %sub.display(), error = %e, "skipping theme"),
            }
        }
        registry
    }

    /// Build a [`ThemeEngine`] for `id`, its four templates registered under the canonical
    /// names. An unknown/stale id resolves to the built-in default (always seeded), so a
    /// misspelled or removed `appearance.theme` degrades to the default rather than erroring.
    /// In practice infallible (only compilable themes are registered), but returns `Result`
    /// because template registration is fallible in principle.
    pub fn build(&self, id: &str) -> Result<ThemeEngine, ThemeError> {
        register_engine(self.resolve(id))
    }

    /// The nav locations the theme `id` declares (`(key, label)`), for the admin's assign UI.
    /// Resolves the id the SAME way [`build`](Self::build) does (an unknown/stale id falls back
    /// to the default), so the locations offered always match the theme actually rendered.
    pub fn locations(&self, id: &str) -> Vec<(String, String)> {
        self.resolve(id).locations.clone()
    }

    /// The widget areas the theme `id` declares (`(key, label)`), resolved like
    /// [`locations`](Self::locations).
    pub fn widget_areas(&self, id: &str) -> Vec<(String, String)> {
        self.resolve(id).widget_areas.clone()
    }

    /// The sources for `id`, falling back to the always-seeded built-in default for an
    /// unknown/stale id (so a misspelled/removed `appearance.theme` degrades to the default
    /// rather than erroring). The single fallback rule shared by [`build`](Self::build) and
    /// [`locations`](Self::locations).
    fn resolve(&self, id: &str) -> &ThemeSources {
        self.themes.get(id).unwrap_or_else(|| {
            self.themes
                .get(DEFAULT_THEME)
                .expect("the built-in default theme is always seeded")
        })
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

/// Register a theme's four sources (plus its optional `404.html`) into a fresh sandboxed
/// [`ThemeEngine`] under the canonical template names. Fails only if a source does not compile
/// (MiniJinja parse error).
fn register_engine(sources: &ThemeSources) -> Result<ThemeEngine, ThemeError> {
    let mut theme = ThemeEngine::new(SandboxLimits::default());
    theme.add_template(BASE_TEMPLATE.to_owned(), sources.base.clone())?;
    theme.add_template(SINGLE_TEMPLATE.to_owned(), sources.single.clone())?;
    theme.add_template(HOME_TEMPLATE.to_owned(), sources.home.clone())?;
    theme.add_template(PAGE_WIDE_TEMPLATE.to_owned(), sources.page_wide.clone())?;
    if let Some(not_found) = &sources.not_found {
        theme.add_template(NOT_FOUND_TEMPLATE.to_owned(), not_found.clone())?;
    }
    Ok(theme)
}

/// The current live theme: the built [`ThemeEngine`] paired with the `appearance.theme` id it
/// was built from. The id is kept so the regen loop can rebuild only when the active theme
/// actually changes, not on every `Setting` write.
struct ThemeState {
    /// The **requested** `appearance.theme` id this engine was built for — used solely for
    /// change-detection. It may differ from the theme actually rendered: an unknown id resolves
    /// to the built-in default via [`ThemeRegistry::build`], yet the requested id is stored
    /// verbatim so that later fixing the typo (or restoring a removed theme's folder) is
    /// re-detected as a change (self-healing). Do NOT read it as "the theme currently on screen".
    id: String,
    engine: Arc<ThemeEngine>,
    /// The nav locations the CURRENTLY RENDERED theme declares (resolved via
    /// [`ThemeRegistry::locations`], so a fallback to the default carries the default's
    /// locations). Kept beside the engine so the admin assign UI + a theme swap stay in lockstep.
    locations: Vec<(String, String)>,
    /// The widget areas the CURRENTLY RENDERED theme declares, kept in lockstep like
    /// `locations`.
    widget_areas: Vec<(String, String)>,
}

/// A cheaply-cloneable handle to the current live public theme, bundling the boot-immutable
/// [`ThemeRegistry`] with the currently-built engine. Shared between the HTTP read path (which
/// frames every page + renders the Appearance picker) and the [`ServeEngine`](crate::ServeEngine)
/// regen loop (which rebuilds + swaps the engine when `appearance.theme` changes). A theme
/// switch takes effect with no restart and — because cached page envelopes hold only
/// theme-agnostic body HTML — with no page-cache eviction.
///
/// Reads clone the inner engine `Arc` under a short read lock; a swap replaces it under a short
/// write lock. Holding the cloned `Arc` for one render means a concurrent swap can never tear an
/// in-flight render. The [`current_id`](Self::current_id) → build → set sequence in
/// [`swap_to`](Self::swap_to) is race-free ONLY because the sequential regen loop is the SOLE
/// writer (like the settings/authors/redirects handles); the admin PUT must persist the `Setting`
/// and let the change feed drive `swap_to`, never call it directly.
#[derive(Clone)]
pub struct ThemeHandle {
    registry: Arc<ThemeRegistry>,
    state: Arc<RwLock<ThemeState>>,
}

impl ThemeHandle {
    /// Seed the handle from `registry`, building the engine for `id` (at startup, from the live
    /// `appearance.theme` setting). On a build error falls back to the built-in default, so boot
    /// can never fail on a themes-dir problem (defensive — `registered ⇒ buildable` and an
    /// unknown id already resolves to the default inside [`ThemeRegistry::build`]). The stored
    /// id is the REQUESTED `id` verbatim.
    pub fn new(registry: ThemeRegistry, id: &str) -> Result<Self, ThemeError> {
        let engine = match registry.build(id) {
            Ok(engine) => engine,
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "building the boot theme; falling back to the default");
                registry.build(DEFAULT_THEME)?
            }
        };
        let locations = registry.locations(id);
        let widget_areas = registry.widget_areas(id);
        Ok(Self {
            registry: Arc::new(registry),
            state: Arc::new(RwLock::new(ThemeState {
                id: id.to_owned(),
                engine: Arc::new(engine),
                locations,
                widget_areas,
            })),
        })
    }

    /// The current built theme engine. Cloning the `Arc` is cheap; hold it for one render.
    pub fn current(&self) -> Arc<ThemeEngine> {
        Arc::clone(&self.state.read().engine)
    }

    /// The `appearance.theme` id the current engine was built from — for change-detection (see
    /// [`ThemeState::id`]; it names the *requested* theme, which may differ from the rendered
    /// one when the id is unknown/removed).
    pub fn current_id(&self) -> String {
        self.state.read().id.clone()
    }

    /// Rebuild + swap to `id` via the registry, IFF the active id changed. Keeps the current
    /// theme on a build error (never serve a broken one). The REQUESTED `id` is stored verbatim,
    /// so restoring a removed theme (or fixing a typo) is re-detected as a change.
    ///
    /// Lock discipline: NO lock is held across `registry.build` (MiniJinja compilation) or across
    /// the read→write transition — `parking_lot::RwLock` is non-reentrant, and holding it would
    /// both self-deadlock and stall every HTTP reader for the whole compile. Race-free only under
    /// the single-writer discipline documented on the type.
    pub fn swap_to(&self, id: &str) {
        if self.current_id() == id {
            return;
        }
        match self.registry.build(id) {
            Ok(engine) => {
                self.set(id, engine);
                tracing::info!(theme = %id, "swapped live public theme");
            }
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "building the new theme; keeping the current one")
            }
        }
    }

    /// The selectable theme choices for the Appearance picker. Always includes the CURRENT id:
    /// if the active theme's folder was removed/renamed after its id was saved, the registry no
    /// longer lists it, but the admin Save PUTs the full value set and `coerce_values` rejects an
    /// out-of-vocab `Select` — so append the current id as an "(unavailable)" option to keep
    /// every settings PUT valid while still letting the admin switch to a real theme.
    pub fn choices(&self) -> Vec<Choice> {
        let mut choices = self.registry.choices();
        let current = self.current_id();
        if !choices.iter().any(|c| c.value == current) {
            choices.push(Choice {
                value: current.clone(),
                label: format!("{current} (unavailable)"),
            });
        }
        choices
    }

    /// The nav locations the currently-rendered theme declares (`(key, human label)`), for
    /// the admin's *assign a menu to a location* surface. Read under a short read lock.
    pub fn locations(&self) -> Vec<(String, String)> {
        self.state.read().locations.clone()
    }

    /// The widget areas the currently-rendered theme declares (`(key, human label)`), for the
    /// admin Widgets screen's area picker.
    pub fn widget_areas(&self) -> Vec<(String, String)> {
        self.state.read().widget_areas.clone()
    }

    /// Replace the current theme (id + engine + declared locations + widget areas) under one short write lock.
    /// Private: the only caller is [`swap_to`](Self::swap_to), which enforces the lock +
    /// single-writer discipline.
    fn set(&self, id: &str, engine: ThemeEngine) {
        let locations = self.registry.locations(id);
        let widget_areas = self.registry.widget_areas(id);
        let mut state = self.state.write();
        state.id = id.to_owned();
        state.engine = Arc::new(engine);
        state.locations = locations;
        state.widget_areas = widget_areas;
    }
}

mod load;
#[cfg(test)]
mod tests;
