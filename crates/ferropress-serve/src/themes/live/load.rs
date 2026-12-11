//! Loading what an instance serves for one theme with a stored lineage (theme-editing design,
//! section 2.5): the live revision and its parent as the fallback; if the live revision does
//! not load, the newest earlier revision that does; failing that, a file theme's own folder
//! (a store-owned theme has none of its own, so it is then not served).

use ferropress_core::error::CoreError;
use ferropress_theme::SandboxLimits;

use super::{FallbackSources, ServedTheme};
use crate::themes::files::ThemeFiles;
use crate::themes::load::load_theme_detailed_within;
use crate::themes::stored::{
    Origin, Revision, StoredThemeError, StoredThemes, ThemeState, TreeReadError,
};
use crate::themes::{ThemeRegistry, ThemeSources};

/// What loading a theme's stored lineage produced.
pub(super) enum Loaded {
    /// Serve this: [`ServedTheme::deleted`] for a deleted store-owned theme; `None` for any
    /// other deleted theme.
    Serve(Option<Box<ServedTheme>>),
    /// The live revision may load if tried again (see [`RevisionError::may_load_later`]):
    /// keep serving what is served and try again. Holds why, for a person.
    Waiting(String),
}

/// Why one revision could not be served.
enum RevisionError {
    /// Bytes not stored (yet).
    MissingBytes(String),
    /// It does not load: a missing record, corrupt bytes, or a tree this binary refuses.
    Refused(String),
    /// The server failed its smoke renders through every retry (a stall, a full render
    /// queue): nothing is known against the tree, and it may well load once the host
    /// recovers.
    HostBusy(String),
}

impl RevisionError {
    fn message(&self) -> &str {
        match self {
            Self::MissingBytes(m) | Self::Refused(m) | Self::HostBusy(m) => m,
        }
    }

    /// Why the revision is waited for, when it may load if tried again later without any
    /// change to the store's records (its bytes may yet be stored, or the host may recover);
    /// `None` when it will not.
    fn may_load_later(&self) -> Option<String> {
        match self {
            Self::MissingBytes(_) => Some("its stored bytes are not here yet".to_owned()),
            Self::HostBusy(_) => self.host_busy_reason(),
            Self::Refused(_) => None,
        }
    }

    /// Why the revision is waited for when the server failed to check it; `None` for any
    /// other failure. A host failure says nothing against the revision, so it is never
    /// decided on, not even once the retries are spent: the caller keeps serving what it
    /// serves.
    fn host_busy_reason(&self) -> Option<String> {
        match self {
            Self::HostBusy(m) => Some(format!("the server failed to check it ({m})")),
            Self::MissingBytes(_) | Self::Refused(_) => None,
        }
    }
}

/// Load what to serve for `state`'s theme, or [`Loaded::Waiting`] for the caller to keep
/// serving what it serves and try again:
///
/// - a live revision whose bytes are not stored yet is waited for unless `give_up`, without
///   loading any other revision;
/// - a live revision the server failed to check (its smoke renders failed on the host's
///   account) is waited for even when `give_up`, as nothing is known against it;
/// - otherwise the newest earlier revision that loads is served, but one the server failed
///   to check stops that search, waiting rather than skipping to an older one.
///
/// The loader smoke-renders under `limits`. `folder` is the themes dir's registry: a revision
/// whose tree is exactly the theme's folder is served from the sources already loaded from
/// it, reading no blob. `Err` only for a store that cannot be reached, which the caller
/// retries; every other failure is a revision that does not load.
pub(super) async fn load_lineage(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    state: &ThemeState,
    give_up: bool,
    limits: &SandboxLimits,
) -> Result<Loaded, CoreError> {
    let theme_id = state.theme_id.as_str();
    let store_owned = state.origin == Origin::Store;
    if state.deleted_at.is_some() {
        return Ok(Loaded::Serve(
            store_owned.then(|| Box::new(ServedTheme::deleted(state.live))),
        ));
    }
    let live_error = match load_revision(stored, folder, theme_id, state.live, limits).await? {
        Ok((revision, sources)) => {
            let fallback =
                load_fallback(stored, folder, theme_id, &revision, give_up, limits).await?;
            return Ok(Loaded::Serve(Some(Box::new(ServedTheme {
                live: state.live,
                served: Some(state.live),
                sources: Some(sources),
                fallback: fallback.sources,
                fallback_error: fallback.error,
                load_error: None,
                hides_folder: store_owned,
                deleted: false,
                waiting: fallback.waiting,
            }))));
        }
        Err(e) => e,
    };
    if let Some(why) = live_error.host_busy_reason() {
        return Ok(Loaded::Waiting(why));
    }
    if !give_up && let Some(why) = live_error.may_load_later() {
        return Ok(Loaded::Waiting(why));
    }
    tracing::error!(theme = %theme_id, revision = state.live, error = %live_error.message(), "the live theme revision does not load; serving the newest earlier one that does");
    let load_error = Some(format!("r{}: {}", state.live, live_error.message()));
    for number in (1..state.live).rev() {
        match load_revision(stored, folder, theme_id, number, limits).await? {
            Ok((_, sources)) => {
                tracing::warn!(theme = %theme_id, live = state.live, served = number, "serving an earlier theme revision in place of the live one");
                return Ok(Loaded::Serve(Some(Box::new(ServedTheme {
                    live: state.live,
                    served: Some(number),
                    sources: Some(sources),
                    fallback: None,
                    fallback_error: None,
                    load_error,
                    hides_folder: store_owned,
                    deleted: false,
                    waiting: None,
                }))));
            }
            // The server could not check this one: whether it (or an older one) should serve
            // is unknown, so decide nothing and keep serving what is served.
            Err(e) if e.host_busy_reason().is_some() => {
                tracing::warn!(theme = %theme_id, revision = number, error = %e.message(), "the server failed to check an earlier theme revision; keeping what is served");
                let why = format!(
                    "it does not load, and the server failed to check r{number}, the newest \
                     earlier revision ({})",
                    e.message()
                );
                return Ok(Loaded::Waiting(why));
            }
            Err(e) => {
                tracing::warn!(theme = %theme_id, revision = number, error = %e.message(), "an earlier theme revision does not load either");
            }
        }
    }
    if store_owned {
        tracing::error!(theme = %theme_id, live = state.live, "no stored revision of the store-owned theme loads; it is not served");
    } else {
        tracing::error!(theme = %theme_id, live = state.live, "no stored revision of the theme loads; serving its folder");
    }
    Ok(Loaded::Serve(Some(Box::new(ServedTheme {
        live: state.live,
        served: None,
        sources: None,
        fallback: None,
        fallback_error: None,
        load_error,
        hides_folder: store_owned,
        deleted: false,
        waiting: None,
    }))))
}

/// What loading a live revision's fallback produced.
#[derive(Default)]
struct FallbackLoad {
    /// The fallback, when it loads.
    sources: Option<FallbackSources>,
    /// Why it is waited for, when it is.
    waiting: Option<String>,
    /// Why there is none though the live revision has a parent, when that parent does not
    /// load and is not waited for.
    error: Option<String>,
}

/// The fallback for live revision `live` (section 4.4), why it is waited for when it is, and
/// why there is none when its parent does not load.
///
/// The fallback is `live`'s parent, or nothing for revision 1 or a parent that does not load
/// (logged, and said in [`FallbackLoad::error`]: the live revision is still served). A parent
/// that may load later is waited for as the live revision is ([`load_lineage`]): one whose
/// bytes are not stored yet unless `give_up`, one the server failed to check always. The live
/// revision serves meanwhile, without a fallback, and [`FallbackLoad::waiting`] says why, so
/// the caller tries the parent again.
async fn load_fallback(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    theme_id: &str,
    live: &Revision,
    give_up: bool,
    limits: &SandboxLimits,
) -> Result<FallbackLoad, CoreError> {
    if live.parent == 0 {
        return Ok(FallbackLoad::default());
    }
    let parent = live.parent;
    let error = match load_revision(stored, folder, theme_id, parent, limits).await? {
        Ok((_, sources)) => {
            let sources = Some(FallbackSources {
                revision: parent,
                sources,
            });
            return Ok(FallbackLoad {
                sources,
                ..FallbackLoad::default()
            });
        }
        Err(e) => e,
    };
    let wait = error
        .host_busy_reason()
        .or_else(|| (!give_up).then(|| error.may_load_later()).flatten());
    Ok(match wait {
        Some(why) => {
            tracing::warn!(theme = %theme_id, revision = parent, error = %error.message(), "the fallback theme revision may load later; serving the live one without a fallback meanwhile");
            FallbackLoad {
                waiting: Some(format!("r{parent} (the fallback): {why}; trying again")),
                ..FallbackLoad::default()
            }
        }
        None => {
            tracing::warn!(theme = %theme_id, revision = parent, error = %error.message(), "the fallback theme revision does not load; serving the live one without a fallback");
            FallbackLoad {
                error: Some(format!("r{parent}: {}", error.message())),
                ..FallbackLoad::default()
            }
        }
    })
}

/// Load again the fallback of the live revision `current` serves for `state`'s theme, which
/// was waited for ([`ServedTheme::awaits_fallback_of`]), keeping the live revision's sources
/// as they are. Returns `current` with its fallback, or still waiting for it.
pub(super) async fn reload_fallback(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    state: &ThemeState,
    current: ServedTheme,
    give_up: bool,
    limits: &SandboxLimits,
) -> Result<ServedTheme, CoreError> {
    let theme_id = state.theme_id.as_str();
    let live = match stored.revision(theme_id, state.live).await {
        Ok(live) => live,
        Err(StoredThemeError::Store(e @ CoreError::Unavailable(_))) => return Err(e),
        Err(e) => {
            // Its record read a moment ago: keep serving the revision, without a fallback.
            tracing::error!(theme = %theme_id, revision = state.live, error = %e, "cannot read the live theme revision again for its fallback; serving it without one");
            return Ok(ServedTheme {
                fallback: None,
                fallback_error: Some(format!("r{}'s record does not read again: {e}", state.live)),
                waiting: None,
                ..current
            });
        }
    };
    let fallback = load_fallback(stored, folder, theme_id, &live, give_up, limits).await?;
    Ok(ServedTheme {
        fallback: fallback.sources,
        fallback_error: fallback.error,
        waiting: fallback.waiting,
        ..current
    })
}

/// Revision `number` of `theme_id`, loaded through the same validating loader as a folder.
/// The outer `Err` is an unreachable store.
async fn load_revision(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    theme_id: &str,
    number: u64,
    limits: &SandboxLimits,
) -> Result<Result<(Revision, ThemeSources), RevisionError>, CoreError> {
    let revision = match stored.revision(theme_id, number).await {
        Ok(revision) => revision,
        Err(StoredThemeError::Store(e @ CoreError::Unavailable(_))) => return Err(e),
        Err(e) => return Ok(Err(RevisionError::Refused(e.to_string()))),
    };
    if folder.tree_hash(theme_id) == Some(revision.tree_hash.as_str())
        && let Some(sources) = folder.sources_of(theme_id)
    {
        return Ok(Ok((revision, sources.clone())));
    }
    let files = match stored.revision_files(theme_id, number).await {
        Ok((_, files)) => files,
        Err(TreeReadError::MissingBytes { path, sha256 }) => {
            return Ok(Err(RevisionError::MissingBytes(format!(
                "the stored bytes of {path} (blob {sha256}) are missing"
            ))));
        }
        Err(TreeReadError::Other(StoredThemeError::Store(e @ CoreError::Unavailable(_)))) => {
            return Err(e);
        }
        Err(TreeReadError::Other(e)) => return Ok(Err(RevisionError::Refused(e.to_string()))),
    };
    Ok(load_files(theme_id, files, limits.clone())
        .await
        .map(|sources| (revision, sources)))
}

/// Load `files` as theme `theme_id` off the async runtime (the loader compiles and
/// smoke-renders every template, under `limits`). A tree whose manifest names another id is
/// refused; one the server failed to smoke-render is [`RevisionError::HostBusy`].
async fn load_files(
    theme_id: &str,
    files: ThemeFiles,
    limits: SandboxLimits,
) -> Result<ThemeSources, RevisionError> {
    let loaded = tokio::task::spawn_blocking(move || load_theme_detailed_within(files, limits))
        .await
        .map_err(|e| RevisionError::Refused(format!("loading the theme panicked: {e}")))?
        .map_err(|e| {
            if e.host {
                RevisionError::HostBusy(e.message)
            } else {
                RevisionError::Refused(e.message)
            }
        })?;
    if loaded.id != theme_id {
        return Err(RevisionError::Refused(format!(
            "its theme.toml names theme {:?}, not {theme_id:?}",
            loaded.id
        )));
    }
    Ok(loaded.sources)
}
