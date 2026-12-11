//! Serving stored theme revisions on every instance (theme-editing design, sections 2.5 and
//! 4.4).
//!
//! A theme with a stored lineage is served from its **live revision**, whatever this
//! instance's image holds: [`LiveThemes`] reads every `ThemeState`, loads each live
//! revision's tree from the blob store through the same validating loader as a folder (or
//! takes the folder's sources when the tree is exactly the folder), and lays the result over
//! the themes dir's registry in the [`ThemeHandle`]. The regen loop calls
//! [`LiveThemes::refresh`] on every `ThemeState` change from the store's change feed, so a
//! publish or revert by any instance reaches every instance with no broadcast and no polling.
//! The handle swaps the registry and engines together under its writer lock, and a request
//! reads them in one step ([`ThemeHandle::serving`]), so a swap is atomic per request. Page
//! caches hold no theme output, so a swap evicts and regenerates nothing.
//!
//! Beside each live revision the handle holds its parent as the **fallback**: a request the
//! live templates fail to render is rendered with it ([`Serving::serve_path`]), logged, and
//! counted; [`LiveThemes::report_failures`] writes the counts to `ThemeState` at most once a
//! minute. The asset route serves the fallback's asset version as current too.
//!
//! A live revision that does not load is replaced by the newest earlier one that does, or
//! failing that the folder, and the handle's [`LiveStatus`] says so. When it failed only
//! because its bytes are not stored yet (a writer stores them just after its commit,
//! `theme-editing-history.md` section 11.8), or because the server failed its smoke renders
//! through the loader's own retries (a stall or a full render queue, the host's failure and
//! not the revision's: [`super::host_retry`]), the instance keeps serving what it served, its
//! [`LiveStatus::waiting`] says what it waits for, and it tries again ([`retry`]); a
//! store-owned theme with nothing served yet (one just made) meanwhile serves nothing and
//! hides any folder of its id, as when none of its revisions loads. Bytes still missing after
//! the first attempts (about a minute) are given up on: the newest earlier revision that loads
//! serves, and a revision whose bytes arrive later is picked up at the theme's next
//! `ThemeState` change, the next change-feed gap, or a restart. A revision the server still
//! fails to check is never decided on: what is served stays, and it is tried again every
//! minute until the host recovers. The same holds for the live revision's fallback: while
//! the server fails to check it, the live revision serves without one and the fallback is
//! tried again.

mod failures;
mod load;
mod locks;
mod registry;
mod retry;
mod serving;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::query::Change;
use ferropress_theme::SandboxLimits;

use self::load::Loaded;
use self::locks::{ThemeLoad, ThemeLocks};
use self::retry::RetryChains;

pub use self::failures::{FailureLog, REPORT_INTERVAL};
pub use self::registry::ServedAsset;
pub(crate) use self::serving::FallbackEngine;
pub use self::serving::Serving;
use super::stored::{STATE_TYPE, StoredThemeError, StoredThemes};
use super::{ThemeHandle, ThemeSources};

/// What this instance serves for one theme with a stored lineage.
#[derive(Clone)]
pub(in crate::themes) struct ServedTheme {
    /// The lineage's live revision when this was loaded.
    pub(in crate::themes) live: u64,
    /// The revision served: `live`, an earlier one when live does not load, or `None` when
    /// none loads and the folder is served.
    pub(in crate::themes) served: Option<u64>,
    /// The served revision's sources; `None` when the folder is served.
    pub(in crate::themes) sources: Option<ThemeSources>,
    /// The live revision's parent, when live is served and its parent loads.
    pub(in crate::themes) fallback: Option<FallbackSources>,
    /// Why the live revision served has no fallback though it has a parent, when that
    /// parent does not load (and is not waited for).
    pub(in crate::themes) fallback_error: Option<String>,
    /// Why the live revision is not served, when it is not.
    pub(in crate::themes) load_error: Option<String>,
    /// Whether a folder of the theme's id must stay hidden when no stored revision is
    /// served: a store-owned theme's id is its own, deleted or not (section 3.7, history
    /// section 11.6), so a folder that shares it never shows through in its place.
    pub(in crate::themes) hides_folder: bool,
    /// A deleted store-owned theme: nothing of it is served, and it hides any folder of its
    /// id ([`ServedTheme::deleted`]).
    pub(in crate::themes) deleted: bool,
    /// What this instance waits for and tries again, when it waits: the lineage's live
    /// revision, which may load later (what is served is kept meanwhile), or the fallback of
    /// the live revision served. Always `None` once everything that should serve does.
    pub(in crate::themes) waiting: Option<String>,
}

/// A fallback revision's sources.
#[derive(Clone)]
pub(in crate::themes) struct FallbackSources {
    pub(in crate::themes) revision: u64,
    pub(in crate::themes) sources: ThemeSources,
}

/// What this instance serves for a theme with a stored lineage, for the admin's theme list
/// (`list_themes`' `this_server`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStatus {
    /// The lineage's live revision.
    pub live: u64,
    /// The revision served; `None` when no stored revision loads and the folder is served.
    pub served: Option<u64>,
    /// The revision a request the live templates fail to render falls back to.
    pub fallback: Option<u64>,
    /// Why the live revision served has no fallback though it has a parent: the parent does
    /// not load, so a request the live templates fail to render gets the error page. `None`
    /// when it has its fallback, when it has no parent (revision 1), or when the fallback is
    /// waited for (`waiting` says so).
    pub fallback_error: Option<String>,
    /// Why the live revision is not served, when it is not.
    pub load_error: Option<String>,
    /// What this instance is waiting for and trying again, when it is: a live revision it
    /// cannot load yet (its bytes are not stored, or the server failed to check it), while it
    /// keeps serving what it served; or the fallback of the live revision it serves. `live`,
    /// `served` and `fallback` describe what is served meanwhile.
    pub waiting: Option<String>,
}

impl ServedTheme {
    /// What a deleted store-owned theme leaves served: no revision, and its id withheld
    /// from any folder that has it, until it is restored.
    pub(in crate::themes) fn deleted(live: u64) -> Self {
        Self {
            live,
            served: None,
            sources: None,
            fallback: None,
            fallback_error: None,
            load_error: None,
            hides_folder: true,
            deleted: true,
            waiting: None,
        }
    }

    /// What to serve for `state`'s theme while its live revision is waited for (its bytes
    /// are not stored yet, `super::stored`, history section 11.8; or the server failed to
    /// check it), `why` saying so: `current` (what this instance serves for it now) as it is,
    /// noting the wait. With nothing served yet, no revision: a file theme's folder serves,
    /// and a store-owned theme's id is withheld from any folder that has it, as when none of
    /// its revisions loads.
    fn while_waiting(state: &super::stored::ThemeState, current: Option<Self>, why: &str) -> Self {
        let waiting = Some(format!("r{}: {why}; trying again", state.live));
        match current {
            Some(current) => Self { waiting, ..current },
            None => Self {
                live: state.live,
                served: None,
                sources: None,
                fallback: None,
                fallback_error: None,
                load_error: None,
                hides_folder: state.origin == super::stored::Origin::Store,
                deleted: false,
                waiting,
            },
        }
    }

    /// Whether this already serves `state`'s live revision as it should, so loading it
    /// again would change nothing. Never while something is waited for: a wait noted on
    /// what is kept serving, even of the same `live`, is loaded again.
    fn serves_live_of(&self, state: &super::stored::ThemeState) -> bool {
        !self.deleted
            && state.deleted_at.is_none()
            && self.live == state.live
            && self.load_error.is_none()
            && self.waiting.is_none()
    }

    /// Whether this serves `state`'s live revision itself and waits only for its fallback:
    /// loading the fallback again is then all that is left to do.
    fn awaits_fallback_of(&self, state: &super::stored::ThemeState) -> bool {
        !self.deleted
            && state.deleted_at.is_none()
            && self.live == state.live
            && self.served == Some(state.live)
            && self.load_error.is_none()
            && self.fallback.is_none()
            && self.waiting.is_some()
    }

    pub(in crate::themes) fn status(&self) -> LiveStatus {
        LiveStatus {
            live: self.live,
            served: self.served,
            fallback: self.fallback.as_ref().map(|f| f.revision),
            fallback_error: self.fallback_error.clone(),
            load_error: self.load_error.clone(),
            waiting: self.waiting.clone(),
        }
    }
}

/// Keeps a [`ThemeHandle`] serving every theme's live stored revision. Cheap to clone.
#[derive(Clone)]
pub struct LiveThemes {
    stored: StoredThemes,
    handle: ThemeHandle,
    /// Serializes the loads of each theme, so an older read never replaces a newer one in
    /// the handle, while the loads of different themes never wait on each other.
    locks: Arc<ThemeLocks>,
    /// Each theme's current chain of retries ([`retry`]).
    retries: Arc<RetryChains>,
    /// The limits [`Self::load_limits`] gives, shared by the clones.
    #[cfg(test)]
    load_limits: Arc<std::sync::Mutex<SandboxLimits>>,
    /// The schedule [`Self::retry_schedule`] gives, shared by the clones.
    #[cfg(test)]
    retry_schedule: Arc<std::sync::Mutex<retry::RetrySchedule>>,
    /// How many retries have run (passed their chain's check), shared by the clones.
    #[cfg(test)]
    retries_run: Arc<std::sync::atomic::AtomicUsize>,
}

impl LiveThemes {
    pub fn new(stored: StoredThemes, handle: ThemeHandle) -> Self {
        Self {
            stored,
            handle,
            locks: Arc::default(),
            retries: Arc::default(),
            #[cfg(test)]
            load_limits: Arc::default(),
            #[cfg(test)]
            retry_schedule: Arc::default(),
            #[cfg(test)]
            retries_run: Arc::default(),
        }
    }

    /// The handle this keeps current.
    pub fn handle(&self) -> &ThemeHandle {
        &self.handle
    }

    /// Load every theme's live revision and serve them, replacing whatever the handle
    /// served before (at boot, and after a change-feed gap). Themes whose live revision
    /// already serves are not loaded again.
    ///
    /// Every theme not being loaded right now is loaded under its own lock and served in one
    /// publish. A theme some other load holds (a retry the host stalls, say), or one created
    /// while this ran, is refreshed after that, on its own, so it holds up none of the others.
    pub async fn refresh_all(&self) -> CoreResult<()> {
        // Every stored lineage, and every theme served now: one whose row is gone stops
        // being served.
        let first = self.stored.states().await.map_err(store_error)?;
        let mut held: BTreeMap<String, ThemeLoad> = BTreeMap::new();
        let mut busy: BTreeSet<String> = BTreeSet::new();
        let mut take = |theme_id: &str| {
            if held.contains_key(theme_id) || busy.contains(theme_id) {
                return;
            }
            match self.locks.try_lock(theme_id) {
                Some(load) => {
                    held.insert(theme_id.to_owned(), load);
                }
                None => {
                    busy.insert(theme_id.to_owned());
                }
            }
        };
        let first_ids = first.states.iter().map(|s| &s.theme_id);
        for theme_id in first_ids.chain(&first.unreadable) {
            take(theme_id);
        }
        for theme_id in self.handle.served_ids() {
            take(&theme_id);
        }
        // Read again under the locks: a load of one of these themes that finished after the
        // first read is never replaced by what that read saw. A theme this read sees first
        // was read before its lock was held, so it is refreshed on its own afterwards, as a
        // busy one is, and reads its state again under its lock.
        let scan = self.stored.states().await.map_err(store_error)?;
        for theme_id in scan.states.iter().map(|s| &s.theme_id) {
            if !held.contains_key(theme_id) {
                busy.insert(theme_id.clone());
            }
        }
        let states: BTreeMap<&str, &super::stored::ThemeState> = scan
            .states
            .iter()
            .map(|s| (s.theme_id.as_str(), s))
            .collect();
        let mut updates = BTreeMap::new();
        let mut waiting = Vec::new();
        for theme_id in held.keys() {
            // A theme whose row this binary cannot read keeps what it serves, as `refresh`
            // does.
            if scan.unreadable.contains(theme_id) {
                continue;
            }
            let theme = match states.get(theme_id.as_str()) {
                None => None,
                Some(state) => match self.load_one(state, false).await? {
                    Loaded::Serve(theme) => theme.map(|t| *t),
                    // It may load later: keep what is served, and come back.
                    Loaded::Waiting(why) => {
                        let current = self.handle.served_theme(theme_id);
                        Some(ServedTheme::while_waiting(state, current, &why))
                    }
                },
            };
            if theme.as_ref().is_some_and(|t| t.waiting.is_some()) {
                waiting.push(theme_id.clone());
            } else {
                self.retries.stop(theme_id);
            }
            updates.insert(theme_id.clone(), theme);
        }
        self.handle.update_served(updates);
        for theme_id in waiting {
            self.retry_later(theme_id, 0);
        }
        drop(held);
        for theme_id in busy {
            self.refresh(&theme_id).await?;
        }
        Ok(())
    }

    /// Serve `theme_id`'s current live revision, after a change to its `ThemeState`.
    pub async fn refresh(&self, theme_id: &str) -> CoreResult<()> {
        self.refresh_attempt(theme_id, None).await
    }

    /// Refresh the theme a `ThemeState` change is about; `false` for a change to another
    /// type. A change that carries no theme id (a deleted row) refreshes every theme.
    pub async fn apply_change(&self, change: &Change) -> CoreResult<bool> {
        if change.type_name.as_str() != STATE_TYPE {
            return Ok(false);
        }
        let theme_id = change
            .fields
            .as_ref()
            .and_then(|f| f.get("theme_id"))
            .and_then(|v| v.as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        match theme_id {
            Some(theme_id) => self.refresh(&theme_id).await?,
            None => self.refresh_all().await?,
        }
        Ok(true)
    }

    /// One attempt at serving `theme_id`'s live revision. `retry` is the index of this
    /// attempt in the [`retry::RetrySchedule`], `None` for one a change started.
    async fn refresh_attempt(&self, theme_id: &str, retry: Option<usize>) -> CoreResult<()> {
        let _load = self.locks.lock(theme_id).await;
        let state = match self.stored.state(theme_id).await {
            Ok(state) => state,
            Err(StoredThemeError::Store(e @ CoreError::Unavailable(_))) => return Err(e),
            Err(e) => {
                // A row this binary cannot read (written by a newer one mid-deploy): keep
                // serving what is served rather than stop the regen loop on it. Only an
                // unreachable store is the loop's to retry, as in `load::load_lineage`.
                tracing::error!(theme = %theme_id, error = %e, "cannot read the theme's state; keeping what is served");
                return Ok(());
            }
        };
        let Some(state) = state else {
            self.retries.stop(theme_id);
            self.handle.set_served_theme(theme_id, None);
            return Ok(());
        };
        if let Some(retry) = retry
            && self
                .handle
                .served_theme(theme_id)
                .is_some_and(|t| t.serves_live_of(&state))
        {
            // A change already brought this revision in while the retry waited.
            tracing::debug!(theme = %theme_id, retry, "theme revision already served");
            return Ok(());
        }
        let give_up = retry.is_some_and(|r| self.retry_schedule().gives_up(r));
        let next = retry.map_or(0, |r| r + 1);
        match self.load_one(&state, give_up).await? {
            Loaded::Serve(theme) => {
                let theme = theme.map(|t| *t);
                let waiting = theme.as_ref().is_some_and(|t| t.waiting.is_some());
                self.handle.set_served_theme(theme_id, theme);
                if waiting {
                    self.retry_later(theme_id.to_owned(), next);
                } else {
                    self.retries.stop(theme_id);
                }
            }
            Loaded::Waiting(why) => {
                match self.handle.served_theme(theme_id) {
                    // What is served stays: only the note of what it waits for changes.
                    Some(current) => {
                        let note = ServedTheme::while_waiting(&state, Some(current), &why);
                        self.handle.note_waiting(theme_id, note.waiting);
                    }
                    None => {
                        let theme = ServedTheme::while_waiting(&state, None, &why);
                        self.handle.set_served_theme(theme_id, Some(theme));
                    }
                }
                self.retry_later(theme_id.to_owned(), next);
            }
        }
        Ok(())
    }

    /// What to serve for `state` ([`Loaded::Serve`]: the live revision, or what replaces it;
    /// for a deleted store-owned theme, [`ServedTheme::deleted`]; `None` for any other
    /// deleted theme), or [`Loaded::Waiting`] to keep serving what is served and try again
    /// when the live revision may load later and `give_up` is false. A live revision this
    /// instance already serves is not loaded again (a `ThemeState` change that leaves `live`
    /// alone, such as a runtime-failure report, costs one read).
    async fn load_one(
        &self,
        state: &super::stored::ThemeState,
        give_up: bool,
    ) -> CoreResult<Loaded> {
        let current = self.handle.served_theme(&state.theme_id);
        if let Some(current) = &current
            && current.serves_live_of(state)
        {
            return Ok(Loaded::Serve(Some(Box::new(current.clone()))));
        }
        let folder = self.handle.folder_registry();
        let limits = self.load_limits();
        if let Some(current) = current
            && current.awaits_fallback_of(state)
        {
            // The live revision serves already: only its fallback is left to load.
            let theme =
                load::reload_fallback(&self.stored, &folder, state, current, give_up, &limits)
                    .await?;
            return Ok(Loaded::Serve(Some(Box::new(theme))));
        }
        load::load_lineage(&self.stored, &folder, state, give_up, &limits).await
    }

    /// The sandbox limits the loader smoke-renders a revision under: the defaults, as for
    /// every live render. Tests set others ([`Self::set_load_limits`]) to stall it.
    fn load_limits(&self) -> SandboxLimits {
        #[cfg(test)]
        {
            self.load_limits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
        #[cfg(not(test))]
        {
            SandboxLimits::default()
        }
    }

    /// Smoke-render revisions under `limits` from now on (a zero wall-clock limit stalls
    /// every render).
    #[cfg(test)]
    fn set_load_limits(&self, limits: SandboxLimits) {
        *self
            .load_limits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = limits;
    }

    /// Write this instance's runtime failures to the store, at most once per
    /// [`REPORT_INTERVAL`], for as long as the process runs. A failed write keeps the
    /// counts for the next round.
    pub async fn report_failures(&self) {
        let log = self.handle.failure_log();
        loop {
            log.recorded().await;
            for (theme_id, failures) in log.take() {
                if let Err(e) = self
                    .stored
                    .record_runtime_failures(&theme_id, &failures)
                    .await
                {
                    tracing::warn!(theme = %theme_id, error = %e, "recording the theme's runtime failures failed; keeping them for the next round");
                    log.add(&theme_id, failures);
                }
            }
            tokio::time::sleep(REPORT_INTERVAL).await;
        }
    }
}

/// A stored-theme read failure as the regen loop's error.
fn store_error(e: super::stored::StoredThemeError) -> CoreError {
    match e {
        super::stored::StoredThemeError::Store(e) => e,
        other => CoreError::Store(other.to_string()),
    }
}
