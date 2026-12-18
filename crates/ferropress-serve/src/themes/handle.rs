//! The live public theme: [`ThemeHandle`], shared by the HTTP read path and the regen loop.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use ferropress_render_form::{Choice, DEFAULT_THEME};
use ferropress_theme::{ThemeEngine, ThemeError};
use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value as JsonValue};

use super::ThemeRegistry;
use super::assets::ThemeAsset;
use super::live::{FailureLog, FallbackEngine, LiveStatus, ServedAsset, ServedTheme, Serving};
use super::settings::ThemeSettings;
use crate::block_styles::BlockStyleOption;
use crate::colors::ColorOption;
use crate::font_sizes::FontSizeOption;
use crate::page_templates::PageTemplateOption;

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
    /// The page templates the CURRENTLY RENDERED theme offers, kept in lockstep like
    /// `locations`, so the choices the admin offers are the templates `engine` registers.
    page_templates: Vec<PageTemplateOption>,
    /// The block styles the CURRENTLY RENDERED theme declares, kept in lockstep like
    /// `locations`, so the styles the editor offers are the ones its CSS draws.
    block_styles: Vec<BlockStyleOption>,
    font_sizes: Vec<FontSizeOption>,
    colors: Vec<ColorOption>,
    /// The `theme_settings` values `engine` was built with (the rendered theme's options,
    /// resolved from the stored values), so a stored-value change rebuilds only when it
    /// changes what the rendered theme sees.
    values: Map<String, JsonValue>,
    /// The rendered theme's fallback revision engine, when it serves a stored revision that
    /// has one (theme-editing design, section 4.4).
    fallback: Option<FallbackEngine>,
    /// The stored revision `engine` renders, when the rendered theme has a stored lineage
    /// and one of its revisions loads.
    revision: Option<u64>,
    /// The id of the theme `engine` renders (`id`, or the built-in default), kept here so a
    /// request reads it with the engine under one lock.
    rendered: String,
}

impl ThemeState {
    /// The state for requested id `id`, rendered by `engine`, as declared in `registry`, with
    /// the rendered theme's fallback engine and served revision from `served`.
    fn new(
        registry: &ThemeRegistry,
        served: &BTreeMap<String, ServedTheme>,
        id: &str,
        engine: ThemeEngine,
        stored: &Map<String, JsonValue>,
    ) -> Self {
        let rendered = registry.rendered_id(id);
        let revision = served.get(rendered).and_then(|t| t.served);
        let fallback = match (
            registry.build_fallback_with(id, stored),
            served.get(rendered),
        ) {
            (
                Some(Ok(engine)),
                Some(ServedTheme {
                    fallback: Some(f), ..
                }),
            ) => Some(FallbackEngine {
                engine: Arc::new(engine),
                revision: f.revision,
            }),
            (Some(Err(e)), _) => {
                // Unreachable in practice: the fallback revision compiled when it loaded.
                tracing::error!(theme = %rendered, error = %e, "building the fallback theme revision; serving the live one without one");
                None
            }
            _ => None,
        };
        Self {
            id: id.to_owned(),
            engine: Arc::new(engine),
            locations: registry.locations(id),
            widget_areas: registry.widget_areas(id),
            page_templates: registry.page_templates(id),
            block_styles: registry.block_styles(id),
            font_sizes: registry.font_sizes(id),
            colors: registry.colors(id),
            values: rendered_values(registry, id, stored),
            fallback,
            revision,
            rendered: rendered.to_owned(),
        }
    }
}

/// The `theme_settings` values the theme rendered for requested id `id` sees, given the
/// stored values `stored`.
fn rendered_values(
    registry: &ThemeRegistry,
    id: &str,
    stored: &Map<String, JsonValue>,
) -> Map<String, JsonValue> {
    let rendered = registry.rendered_id(id);
    registry
        .settings(rendered)
        .map(|s| s.resolve(rendered, stored))
        .unwrap_or_default()
}

/// A cheaply-cloneable handle to the current live public theme: the current [`ThemeRegistry`]
/// plus the engine built from it. Shared between the HTTP read path (which frames every page,
/// serves theme assets, and renders the Appearance picker) and the
/// [`ServeEngine`](crate::ServeEngine) regen loop (which rebuilds + swaps the engine when
/// `appearance.theme` changes). A theme switch takes effect with no restart and — because
/// cached page envelopes hold only theme-agnostic body HTML — with no page-cache eviction.
///
/// **Stored revisions.** The registry served is the themes dir's registry with every theme
/// that has a stored lineage replaced by the revision this instance serves for it, and that
/// revision's fallback beside it ([`super::live`], which keeps them current through
/// [`update_served`](Self::update_served) and [`set_served_theme`](Self::set_served_theme)).
///
/// Reads clone an inner `Arc` under a short read lock; holding the cloned `Arc` for one render
/// means a concurrent swap can never tear an in-flight render. [`serving`](Self::serving)
/// reads the live engine, its fallback and their revisions in one step, for one request.
///
/// **Writers.** Four things change the live theme: [`apply`](Self::apply) (the regen loop on a
/// `Setting` change, and a resync: the active `appearance.theme` and the stored theme options,
/// together), [`reload_dir`](Self::reload_dir) (theme development mode, on an edit under the
/// themes dir), and [`update_served`](Self::update_served) / [`set_served_theme`](Self::set_served_theme)
/// (a stored live revision changed). [`swap_to`](Self::swap_to) switches the theme alone. Each
/// runs its read-current → build → publish sequence under the `writer` mutex, so they can't
/// interleave (a reload can't publish an engine for a theme the regen loop just switched away
/// from), and each publishes the registry and the engines together, so no reader sees one
/// revision's asset versions beside another's engine. The mutex is never taken by a reader, so
/// a slow MiniJinja compile stalls no request. The admin PUT must still persist the `Setting`
/// and let the change feed drive `apply`, never call it directly.
#[derive(Clone)]
pub struct ThemeHandle {
    /// The registry served: `folder` with `served` laid over it.
    registry: Arc<RwLock<Arc<ThemeRegistry>>>,
    /// The themes dir's registry. Replaced only by [`reload_dir`](Self::reload_dir).
    folder: Arc<RwLock<Arc<ThemeRegistry>>>,
    /// What this instance serves for each theme with a stored lineage, by theme id.
    served: Arc<RwLock<Arc<BTreeMap<String, ServedTheme>>>>,
    state: Arc<RwLock<ThemeState>>,
    /// Every stored theme option (`theme.*` `Setting` rows, full key → value), for every
    /// theme, so a switch or a reload resolves the new engine's `theme_settings` without a
    /// store read. Replaced only by [`apply`](Self::apply).
    stored: Arc<RwLock<Arc<Map<String, JsonValue>>>>,
    /// Runtime failures of stored live revisions, waiting to be reported.
    failures: Arc<FailureLog>,
    /// Serializes the writers (see the type docs). Lock order: `reloading`, `writer`, then
    /// `folder`, `served`, `registry`, `state`.
    writer: Arc<Mutex<()>>,
    /// Serializes re-scans of the themes dir ([`reload_dir`](Self::reload_dir)), which
    /// smoke-render every folder without holding `writer`: a scan the host stalls can take
    /// half a minute per folder, and no other writer waits on it.
    reloading: Arc<Mutex<()>>,
    /// The limits a re-scan of the themes dir smoke-renders under, shared by the clones.
    #[cfg(test)]
    folder_limits: Arc<Mutex<ferropress_theme::SandboxLimits>>,
}

impl ThemeHandle {
    /// Seed the handle from `registry`, building the engine for `id` (at startup, from the live
    /// `appearance.theme` setting). On a build error falls back to the built-in default, so boot
    /// can never fail on a themes-dir problem (defensive — `registered ⇒ buildable` and an
    /// unknown id already resolves to the default inside [`ThemeRegistry::build`]). The stored
    /// id is the REQUESTED `id` verbatim.
    pub fn new(registry: ThemeRegistry, id: &str) -> Result<Self, ThemeError> {
        Self::with_values(registry, id, Map::new())
    }

    /// [`new`](Self::new), with the stored theme options (`theme.*` `Setting` rows, see
    /// [`crate::load_theme_values`]) the engine's `theme_settings` resolve from.
    pub fn with_values(
        registry: ThemeRegistry,
        id: &str,
        stored: Map<String, JsonValue>,
    ) -> Result<Self, ThemeError> {
        let engine = match registry.build_with(id, &stored) {
            Ok(engine) => engine,
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "building the boot theme; falling back to the default");
                registry.build_with(DEFAULT_THEME, &stored)?
            }
        };
        let served = Arc::new(BTreeMap::new());
        let state = ThemeState::new(&registry, &served, id, engine, &stored);
        let registry = Arc::new(registry);
        Ok(Self {
            registry: Arc::new(RwLock::new(Arc::clone(&registry))),
            folder: Arc::new(RwLock::new(registry)),
            served: Arc::new(RwLock::new(served)),
            state: Arc::new(RwLock::new(state)),
            stored: Arc::new(RwLock::new(Arc::new(stored))),
            failures: Arc::new(FailureLog::default()),
            writer: Arc::new(Mutex::new(())),
            reloading: Arc::new(Mutex::new(())),
            #[cfg(test)]
            folder_limits: Arc::default(),
        })
    }

    /// The current built theme engine. Cloning the `Arc` is cheap; hold it for one render.
    /// A public page renders through [`serving`](Self::serving) instead, which also holds the
    /// fallback.
    pub fn current(&self) -> Arc<ThemeEngine> {
        Arc::clone(&self.state.read().engine)
    }

    /// The live theme for one request: the live engine, the fallback engine if the rendered
    /// theme holds one, and their revisions, read together under one lock.
    pub fn serving(&self) -> Serving {
        let state = self.state.read();
        Serving {
            live: Arc::clone(&state.engine),
            fallback: state.fallback.clone(),
            theme_id: state.rendered.clone(),
            revision: state.revision,
            failures: Arc::clone(&self.failures),
        }
    }

    /// The `appearance.theme` id the current engine was built from — for change-detection (see
    /// [`ThemeState::id`]; it names the *requested* theme, which may differ from the rendered
    /// one when the id is unknown/removed).
    pub fn current_id(&self) -> String {
        self.state.read().id.clone()
    }

    /// The current registry snapshot.
    fn registry(&self) -> Arc<ThemeRegistry> {
        Arc::clone(&self.registry.read())
    }

    /// The themes dir's registry, without stored revisions.
    pub(crate) fn folder_registry(&self) -> Arc<ThemeRegistry> {
        Arc::clone(&self.folder.read())
    }

    /// The current stored theme options snapshot.
    fn stored(&self) -> Arc<Map<String, JsonValue>> {
        Arc::clone(&self.stored.read())
    }

    /// The runtime failures waiting to be reported.
    pub fn failure_log(&self) -> Arc<FailureLog> {
        Arc::clone(&self.failures)
    }

    /// What this instance serves for theme `id`, if it has a stored lineage.
    pub(in crate::themes) fn served_theme(&self, id: &str) -> Option<ServedTheme> {
        self.served.read().get(id).cloned()
    }

    /// What this instance serves for theme `id`, if it has a stored lineage: the live
    /// revision, the revision served, the fallback, and why live is not served if it is not.
    pub fn live_status(&self, id: &str) -> Option<LiveStatus> {
        self.served.read().get(id).map(ServedTheme::status)
    }

    /// The id of the theme currently rendered (the requested id, or the built-in default when
    /// that is not a registered theme), for the admin's Appearance options.
    pub fn rendered_id(&self) -> String {
        let id = self.current_id();
        self.registry().rendered_id(&id).to_owned()
    }

    /// The options registered theme `id` declares (`None` for an unknown id), for the admin
    /// API that reads and validates them.
    pub fn settings_of(&self, id: &str) -> Option<ThemeSettings> {
        self.registry().settings(id).cloned()
    }

    /// Replace the stored theme options (`theme.*` `Setting` rows, full key → value), keeping
    /// the active theme. See [`apply`](Self::apply). Test-only: it reads the active id before
    /// `apply` takes the writer lock, so a concurrent swap could be undone; production paths
    /// call `apply` with the id they read from settings.
    #[cfg(test)]
    pub(crate) fn set_stored_values(&self, stored: Map<String, JsonValue>) {
        self.apply(&self.current_id(), stored);
    }

    /// Make `id` the active theme and `stored` the stored theme options (`theme.*` `Setting`
    /// rows, full key → value) in one step, as a `Setting` change or a resync needs: the engine
    /// is rebuilt once, and only if the active id changed or the values the rendered theme's
    /// `theme_settings` holds did. Keeps the current engine on a build error (never serve a
    /// broken one); the REQUESTED `id` is stored verbatim, as in [`swap_to`](Self::swap_to).
    pub fn apply(&self, id: &str, stored: Map<String, JsonValue>) {
        let _writer = self.writer.lock();
        let registry = self.registry();
        let changed = self.current_id() != id
            || rendered_values(&registry, id, &stored) != self.state.read().values;
        *self.stored.write() = Arc::new(stored);
        if changed {
            self.rebuild(&registry, id);
        }
    }

    /// Build `id` from `registry` with the stored values and publish it; keep the current
    /// engine on an error. The caller holds the `writer` mutex.
    fn rebuild(&self, registry: &Arc<ThemeRegistry>, id: &str) {
        match self.build_state(registry, id) {
            Ok(state) => {
                *self.state.write() = state;
                tracing::info!(theme = %id, "rebuilt the live public theme");
            }
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "building the live theme; keeping the current one")
            }
        }
    }

    /// The state for `id` built from `registry`, with the stored values and the served
    /// revisions. The caller holds the `writer` mutex.
    fn build_state(&self, registry: &ThemeRegistry, id: &str) -> Result<ThemeState, ThemeError> {
        let stored = self.stored();
        let engine = registry.build_with(id, &stored)?;
        let served = Arc::clone(&self.served.read());
        Ok(ThemeState::new(registry, &served, id, engine, &stored))
    }

    /// Asset `path` of registered theme `id`, with that theme's current asset version (see
    /// [`ThemeRegistry::asset`]).
    pub fn asset(&self, id: &str, path: &str) -> Option<(String, ThemeAsset)> {
        self.registry().asset(id, path)
    }

    /// Asset `path` of registered theme `id` as requested under `version` — the asset route's
    /// lookup (see [`ThemeRegistry::asset_for`]).
    pub fn asset_for(&self, id: &str, version: &str, path: &str) -> Option<ServedAsset> {
        self.registry().asset_for(id, version, path)
    }

    /// Rebuild + swap to `id` via the registry, IFF the active id changed. Keeps the current
    /// theme on a build error (never serve a broken one). The REQUESTED `id` is stored verbatim,
    /// so restoring a removed theme (or fixing a typo) is re-detected as a change.
    ///
    /// Lock discipline: only the `writer` mutex is held across `build` (MiniJinja compilation);
    /// the `state` lock is taken briefly to read and again to publish, so no HTTP reader stalls
    /// for the compile.
    pub fn swap_to(&self, id: &str) {
        let _writer = self.writer.lock();
        if self.current_id() == id {
            return;
        }
        self.rebuild(&self.registry(), id);
    }

    /// Serve each theme of `updates` as it says (its folder, for `None`), leaving every other
    /// theme as it is served, in one publish (boot, and a resync after a change-feed gap). The
    /// themes are merged into what is served under the `writer` lock, so a theme another
    /// writer set meanwhile is kept.
    pub(in crate::themes) fn update_served(&self, updates: BTreeMap<String, Option<ServedTheme>>) {
        if updates.is_empty() {
            return;
        }
        let _writer = self.writer.lock();
        let mut served = (**self.served.read()).clone();
        for (id, theme) in updates {
            match theme {
                Some(theme) => {
                    served.insert(id, theme);
                }
                None => {
                    served.remove(&id);
                }
            }
        }
        self.republish(
            self.folder_registry(),
            Arc::new(served),
            "serving the stored theme revisions",
        );
    }

    /// Serve `theme` for theme `id` (or its folder, for `None`), after its live revision
    /// changed.
    pub(in crate::themes) fn set_served_theme(&self, id: &str, theme: Option<ServedTheme>) {
        let _writer = self.writer.lock();
        let mut served = (**self.served.read()).clone();
        let numbers = theme.as_ref().map(|t| (t.live, t.served, t.deleted));
        match theme {
            Some(theme) => {
                served.insert(id.to_owned(), theme);
            }
            None => {
                served.remove(id);
            }
        }
        let published = self.republish(
            self.folder_registry(),
            Arc::new(served),
            "serving the theme's stored live revision",
        );
        // Logged once requests see it, so the line marks the moment it is served.
        match (published, numbers) {
            (true, Some((_, _, true))) => {
                tracing::info!(theme = %id, "the theme is deleted: neither it nor a folder of its id is served");
            }
            (true, Some((live, served, false))) => {
                tracing::info!(theme = %id, live, served = ?served, "serving the theme's stored live revision");
            }
            _ => {}
        }
    }

    /// The ids of the themes this instance serves a stored lineage for.
    pub(in crate::themes) fn served_ids(&self) -> Vec<String> {
        self.served.read().keys().cloned().collect()
    }

    /// Note on what is served for theme `id` what it waits for (`waiting`), changing nothing
    /// it serves: the registry and the engines stay as they are. Nothing happens if nothing
    /// is served for `id`.
    pub(in crate::themes) fn note_waiting(&self, id: &str, waiting: Option<String>) {
        let _writer = self.writer.lock();
        let mut served = (**self.served.read()).clone();
        let Some(theme) = served.get_mut(id) else {
            return;
        };
        theme.waiting = waiting;
        *self.served.write() = Arc::new(served);
    }

    /// Lay `served` over `folder`, rebuild the active theme from the result, and publish
    /// all of it together: the folder registry, the served revisions, the registry served
    /// and the engines. On a build error nothing is published. The caller holds the `writer`
    /// mutex. Returns whether it published.
    fn republish(
        &self,
        folder: Arc<ThemeRegistry>,
        served: Arc<BTreeMap<String, ServedTheme>>,
        what: &str,
    ) -> bool {
        let registry = Arc::new(folder.overlaid(&served));
        let id = self.current_id();
        let stored = self.stored();
        let state = registry
            .build_with(&id, &stored)
            .map(|engine| ThemeState::new(&registry, &served, &id, engine, &stored));
        match state {
            Ok(state) => {
                // Every lock at once, in the documented order, so no reader sees the new
                // registry's asset versions beside the old engine's asset URLs.
                let mut folder_slot = self.folder.write();
                let mut served_slot = self.served.write();
                let mut registry_slot = self.registry.write();
                let mut state_slot = self.state.write();
                *folder_slot = folder;
                *served_slot = served;
                *registry_slot = registry;
                *state_slot = state;
                true
            }
            // Unreachable in practice: every registered theme and served revision already
            // compiled and rendered at load, and an unknown id builds the default. Should it
            // happen, nothing is published, rather than the new registry beside the old
            // engine, whose asset URLs would then carry versions the registry no longer
            // serves as current.
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "{what}: rebuilding the active theme failed; keeping the current one");
                false
            }
        }
    }

    /// Re-scan the themes dir `dir` after an edit ([`ThemeRegistry::reload`], which keeps the
    /// last good version of a theme whose edit no longer loads) and rebuild the active theme's
    /// engine from the result, publishing the new registry and engine together. Theme
    /// development mode's entry point ([`super::watch`]); callable directly too (tests). A
    /// theme served from a stored revision keeps serving it: its folder is only its base.
    ///
    /// Blocks the calling thread for the scan (it smoke-renders every folder): call it off the
    /// async runtime. Re-scans run one at a time, so a slower, older one never replaces a newer
    /// one; the scan holds no lock another writer takes, and only publishing its result does.
    pub fn reload_dir(&self, dir: &Path) {
        let _reloading = self.reloading.lock();
        let limits = self.folder_limits();
        // Only `reload_dir` replaces the folder registry, so it stays the one scanned from.
        let folder = Arc::new(self.folder_registry().reload_within(dir, limits));
        let _writer = self.writer.lock();
        let served = Arc::clone(&self.served.read());
        self.republish(
            folder,
            served,
            &format!("reloading themes from {}", dir.display()),
        );
        tracing::info!(dir = %dir.display(), "reloaded themes");
    }

    /// Whether the server failed to check some theme folder at the last scan of the themes
    /// dir ([`ThemeRegistry::host_failed_folders`]).
    pub fn has_host_failed_folders(&self) -> bool {
        self.folder_registry()
            .host_failed_folders()
            .next()
            .is_some()
    }

    /// Scan the themes dir `dir` again, as [`reload_dir`](Self::reload_dir) does, if the server
    /// failed to check some folder at the last scan, so a folder that stalled at boot is served
    /// once the host recovers. Returns whether no such folder is left. Blocks the calling
    /// thread for the scan, as [`reload_dir`](Self::reload_dir) does.
    pub fn retry_host_failed_folders(&self, dir: &Path) -> bool {
        if !self.has_host_failed_folders() {
            return true;
        }
        self.reload_dir(dir);
        let left: Vec<_> = self
            .folder_registry()
            .host_failed_folders()
            .map(Path::to_path_buf)
            .collect();
        if !left.is_empty() {
            tracing::warn!(folders = ?left, "the server still fails to check these theme folders");
        }
        left.is_empty()
    }

    /// The limits a re-scan of the themes dir smoke-renders under: the defaults, as for every
    /// live render. Tests set others ([`Self::set_folder_limits`]) to stall it.
    fn folder_limits(&self) -> ferropress_theme::SandboxLimits {
        #[cfg(test)]
        {
            self.folder_limits.lock().clone()
        }
        #[cfg(not(test))]
        {
            ferropress_theme::SandboxLimits::default()
        }
    }

    /// Smoke-render re-scans of the themes dir under `limits` from now on.
    #[cfg(test)]
    pub(crate) fn set_folder_limits(&self, limits: ferropress_theme::SandboxLimits) {
        *self.folder_limits.lock() = limits;
    }

    /// The selectable theme choices for the Appearance picker. Always includes the CURRENT id:
    /// if the active theme's folder was removed/renamed after its id was saved, the registry no
    /// longer lists it, but the admin Save PUTs the full value set and `coerce_values` rejects an
    /// out-of-vocab `Select` — so append the current id as an "(unavailable)" option to keep
    /// every settings PUT valid while still letting the admin switch to a real theme.
    pub fn choices(&self) -> Vec<Choice> {
        let mut choices = self.registry().choices();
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

    /// The page templates the currently-rendered theme offers (Default, Full width, then the
    /// theme's own), for the admin editor's Template picker, the admin API and MCP.
    pub fn page_templates(&self) -> Vec<PageTemplateOption> {
        self.state.read().page_templates.clone()
    }

    /// The block styles the currently-rendered theme declares, for the editor's Style menu,
    /// the importer, the admin API and MCP.
    pub fn block_styles(&self) -> Vec<BlockStyleOption> {
        self.state.read().block_styles.clone()
    }

    /// The font sizes the currently-rendered theme declares, for the editor's Size menu,
    /// the importer, the admin API and MCP.
    pub fn font_sizes(&self) -> Vec<FontSizeOption> {
        self.state.read().font_sizes.clone()
    }

    /// The text colours the currently-rendered theme declares, for the editor's colour
    /// menu, the importer, the admin API and MCP.
    pub fn colors(&self) -> Vec<ColorOption> {
        self.state.read().colors.clone()
    }
}
