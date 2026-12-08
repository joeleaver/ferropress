//! Loading what an instance serves for one theme with a stored lineage (theme-editing design,
//! section 2.5): the live revision and its parent as the fallback; if the live revision does
//! not load, the newest earlier revision that does; failing that, a file theme's own folder
//! (a store-owned theme has none of its own, so it is then not served).

use ferropress_core::error::CoreError;

use super::{FallbackSources, ServedTheme};
use crate::themes::files::ThemeFiles;
use crate::themes::load::load_theme_detailed;
use crate::themes::stored::{
    Origin, Revision, StoredThemeError, StoredThemes, ThemeState, TreeReadError,
};
use crate::themes::{ThemeRegistry, ThemeSources};

/// What loading a theme's stored lineage produced.
pub(super) struct Loaded {
    /// What to serve: [`ServedTheme::deleted`] for a deleted store-owned theme; `None` for
    /// any other deleted theme, and for a live revision only missing its bytes when the
    /// caller will try again (it keeps serving what it serves).
    pub(super) theme: Option<ServedTheme>,
}

/// Why one revision could not be served.
enum RevisionError {
    /// Bytes not stored (yet).
    MissingBytes(String),
    /// It does not load: a missing record, corrupt bytes, or a tree this binary refuses.
    Refused(String),
}

impl RevisionError {
    fn message(&self) -> &str {
        match self {
            Self::MissingBytes(m) | Self::Refused(m) => m,
        }
    }
}

/// Load what to serve for `state`'s theme. A live revision that fails only because its bytes
/// are not stored yet gives `theme: None` unless `give_up`, without loading any other
/// revision: the caller keeps serving what it serves and tries again. `folder` is the themes dir's registry: a revision
/// whose tree is exactly the theme's folder is served from the sources already loaded from
/// it, reading no blob. `Err` only for a store that cannot be reached, which the caller
/// retries; every other failure is a revision that does not load.
pub(super) async fn load_lineage(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    state: &ThemeState,
    give_up: bool,
) -> Result<Loaded, CoreError> {
    let theme_id = state.theme_id.as_str();
    let store_owned = state.origin == Origin::Store;
    if state.deleted_at.is_some() {
        return Ok(Loaded {
            theme: store_owned.then(|| ServedTheme::deleted(state.live)),
        });
    }
    let live_error = match load_revision(stored, folder, theme_id, state.live).await? {
        Ok((revision, sources)) => {
            let fallback = load_fallback(stored, folder, theme_id, &revision).await?;
            return Ok(Loaded {
                theme: Some(ServedTheme {
                    live: state.live,
                    served: Some(state.live),
                    sources: Some(sources),
                    fallback,
                    load_error: None,
                    hides_folder: store_owned,
                    deleted: false,
                }),
            });
        }
        Err(e) => e,
    };
    if matches!(live_error, RevisionError::MissingBytes(_)) && !give_up {
        return Ok(Loaded { theme: None });
    }
    tracing::error!(theme = %theme_id, revision = state.live, error = %live_error.message(), "the live theme revision does not load; serving the newest earlier one that does");
    let load_error = Some(format!("r{}: {}", state.live, live_error.message()));
    for number in (1..state.live).rev() {
        match load_revision(stored, folder, theme_id, number).await? {
            Ok((_, sources)) => {
                tracing::warn!(theme = %theme_id, live = state.live, served = number, "serving an earlier theme revision in place of the live one");
                return Ok(Loaded {
                    theme: Some(ServedTheme {
                        live: state.live,
                        served: Some(number),
                        sources: Some(sources),
                        fallback: None,
                        load_error,
                        hides_folder: store_owned,
                        deleted: false,
                    }),
                });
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
    Ok(Loaded {
        theme: Some(ServedTheme {
            live: state.live,
            served: None,
            sources: None,
            fallback: None,
            load_error,
            hides_folder: store_owned,
            deleted: false,
        }),
    })
}

/// The fallback for live revision `live`: its parent (section 4.4), or nothing for
/// revision 1 or a parent that does not load (logged: the live revision is still served).
async fn load_fallback(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    theme_id: &str,
    live: &Revision,
) -> Result<Option<FallbackSources>, CoreError> {
    if live.parent == 0 {
        return Ok(None);
    }
    Ok(
        match load_revision(stored, folder, theme_id, live.parent).await? {
            Ok((_, sources)) => Some(FallbackSources {
                revision: live.parent,
                sources,
            }),
            Err(e) => {
                tracing::warn!(theme = %theme_id, revision = live.parent, error = %e.message(), "the fallback theme revision does not load; serving the live one without a fallback");
                None
            }
        },
    )
}

/// Revision `number` of `theme_id`, loaded through the same validating loader as a folder.
/// The outer `Err` is an unreachable store.
async fn load_revision(
    stored: &StoredThemes,
    folder: &ThemeRegistry,
    theme_id: &str,
    number: u64,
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
    Ok(load_files(theme_id, files)
        .await
        .map(|sources| (revision, sources))
        .map_err(RevisionError::Refused))
}

/// Load `files` as theme `theme_id` off the async runtime (the loader compiles and
/// smoke-renders every template). A tree whose manifest names another id is refused.
async fn load_files(theme_id: &str, files: ThemeFiles) -> Result<ThemeSources, String> {
    let loaded = tokio::task::spawn_blocking(move || load_theme_detailed(files))
        .await
        .map_err(|e| format!("loading the theme panicked: {e}"))?
        .map_err(|e| e.message)?;
    if loaded.id != theme_id {
        return Err(format!(
            "its theme.toml names theme {:?}, not {theme_id:?}",
            loaded.id
        ));
    }
    Ok(loaded.sources)
}
