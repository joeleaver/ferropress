//! The live public theme: [`ThemeHandle`], shared by the HTTP read path and the regen loop.

use std::path::Path;
use std::sync::Arc;

use ferropress_render_form::{Choice, DEFAULT_THEME};
use ferropress_theme::{ThemeEngine, ThemeError};
use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value as JsonValue};

use super::ThemeRegistry;
use super::assets::ThemeAsset;
use super::settings::ThemeSettings;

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
    /// The `theme_settings` values `engine` was built with (the rendered theme's options,
    /// resolved from the stored values), so a stored-value change rebuilds only when it
    /// changes what the rendered theme sees.
    values: Map<String, JsonValue>,
}

impl ThemeState {
    /// The state for requested id `id`, rendered by `engine`, as declared in `registry`.
    fn new(
        registry: &ThemeRegistry,
        id: &str,
        engine: ThemeEngine,
        stored: &Map<String, JsonValue>,
    ) -> Self {
        Self {
            id: id.to_owned(),
            engine: Arc::new(engine),
            locations: registry.locations(id),
            widget_areas: registry.widget_areas(id),
            values: rendered_values(registry, id, stored),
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
/// Reads clone an inner `Arc` under a short read lock; holding the cloned `Arc` for one render
/// means a concurrent swap can never tear an in-flight render.
///
/// **Writers.** Two things change the live theme: [`apply`](Self::apply) (the regen loop on a
/// `Setting` change, and a resync: the active `appearance.theme` and the stored theme options,
/// together) and [`reload_dir`](Self::reload_dir) (theme development mode, on an edit under the
/// themes dir). [`swap_to`](Self::swap_to) switches the theme alone. Each runs its read-current
/// → build → publish sequence under the `writer` mutex, so they can't interleave (a reload
/// can't publish an engine for a theme the regen loop just switched away from). The mutex is
/// never taken by a reader, so a slow MiniJinja compile stalls no request. The admin PUT must
/// still persist the `Setting` and let the change feed drive `apply`, never call it directly.
#[derive(Clone)]
pub struct ThemeHandle {
    /// The current registry. Replaced only by [`reload_dir`](Self::reload_dir).
    registry: Arc<RwLock<Arc<ThemeRegistry>>>,
    state: Arc<RwLock<ThemeState>>,
    /// Every stored theme option (`theme.*` `Setting` rows, full key → value), for every
    /// theme, so a switch or a reload resolves the new engine's `theme_settings` without a
    /// store read. Replaced only by [`apply`](Self::apply).
    stored: Arc<RwLock<Arc<Map<String, JsonValue>>>>,
    /// Serializes the writers (see the type docs). Lock order: `writer`, then `registry`, then
    /// `state`.
    writer: Arc<Mutex<()>>,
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
        let state = ThemeState::new(&registry, id, engine, &stored);
        Ok(Self {
            registry: Arc::new(RwLock::new(Arc::new(registry))),
            state: Arc::new(RwLock::new(state)),
            stored: Arc::new(RwLock::new(Arc::new(stored))),
            writer: Arc::new(Mutex::new(())),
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

    /// The current registry snapshot.
    fn registry(&self) -> Arc<ThemeRegistry> {
        Arc::clone(&self.registry.read())
    }

    /// The current stored theme options snapshot.
    fn stored(&self) -> Arc<Map<String, JsonValue>> {
        Arc::clone(&self.stored.read())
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
        let stored = self.stored();
        match registry.build_with(id, &stored) {
            Ok(engine) => {
                *self.state.write() = ThemeState::new(registry, id, engine, &stored);
                tracing::info!(theme = %id, "rebuilt the live public theme");
            }
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "building the live theme; keeping the current one")
            }
        }
    }

    /// Asset `path` of registered theme `id`, with that theme's current asset version — the
    /// asset route's lookup (see [`ThemeRegistry::asset`]).
    pub fn asset(&self, id: &str, path: &str) -> Option<(String, ThemeAsset)> {
        self.registry().asset(id, path)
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

    /// Re-scan the themes dir `dir` after an edit ([`ThemeRegistry::reload`], which keeps the
    /// last good version of a theme whose edit no longer loads) and rebuild the active theme's
    /// engine from the result, publishing the new registry and engine together. Theme
    /// development mode's entry point ([`super::watch`]); callable directly too (tests).
    pub fn reload_dir(&self, dir: &Path) {
        let _writer = self.writer.lock();
        let registry = Arc::new(self.registry().reload(dir));
        let id = self.current_id();
        let stored = self.stored();
        match registry.build_with(&id, &stored) {
            Ok(engine) => {
                let state = ThemeState::new(&registry, &id, engine, &stored);
                // Both locks at once, in the documented order, so no reader sees the new
                // registry's asset versions beside the old engine's asset URLs.
                let mut registry_slot = self.registry.write();
                let mut state_slot = self.state.write();
                *registry_slot = registry;
                *state_slot = state;
                tracing::info!(theme = %id, dir = %dir.display(), "reloaded themes");
            }
            // Unreachable in practice: every registered theme already compiled and rendered at
            // load, and an unknown id builds the default. Should it happen, the whole reload is
            // dropped rather than publishing the new registry beside the old engine, whose
            // asset URLs would then carry versions the registry no longer serves as current.
            Err(e) => {
                tracing::error!(theme = %id, error = %e, "rebuilding the active theme after an edit; keeping the current one")
            }
        }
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
}
