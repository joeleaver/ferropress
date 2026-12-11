//! The registry an instance serves from: the themes dir's registry with each stored live
//! revision laid over its theme, and the fallback revisions beside them.

use std::collections::BTreeMap;

use ferropress_theme::{ThemeEngine, ThemeError};
use serde_json::{Map, Value as JsonValue};

use super::ServedTheme;
use crate::themes::assets::ThemeAsset;
use crate::themes::{ThemeRegistry, register_engine};

/// A theme asset as the asset route serves it.
#[derive(Debug, Clone)]
pub struct ServedAsset {
    pub asset: ThemeAsset,
    /// Whether the requested version is one this instance serves as current: the live
    /// revision's, or while a fallback is held, the fallback's (section 4.4). A current asset
    /// is `immutable`; any other version gets the live file with `no-cache`.
    pub current: bool,
}

impl ThemeRegistry {
    /// This registry (the themes dir's) with each of `served`'s themes replaced by the
    /// revision it serves, and its fallback revision recorded beside it. A file theme
    /// served from its folder keeps the folder's sources; a stored theme with no folder (a
    /// store-owned one) is added; and a store-owned theme serving no revision (deleted, or
    /// none loads, or its bytes are not stored yet) removes any folder of its id rather than
    /// let it stand in.
    pub(in crate::themes) fn overlaid(
        &self,
        served: &BTreeMap<String, ServedTheme>,
    ) -> ThemeRegistry {
        let mut themes = self.themes.clone();
        let mut fallbacks = BTreeMap::new();
        for (id, theme) in served {
            match &theme.sources {
                Some(sources) => {
                    themes.insert(id.clone(), sources.clone());
                }
                // A store-owned theme's id is its own: a folder of that id never stands in.
                None if theme.hides_folder => {
                    themes.remove(id);
                }
                None => {}
            }
            if let Some(fallback) = &theme.fallback {
                fallbacks.insert(id.clone(), fallback.sources.clone());
            }
        }
        ThemeRegistry {
            themes,
            origins: self.origins.clone(),
            fallbacks,
            host_failed: self.host_failed.clone(),
        }
    }

    /// The tree hash of the files registered theme `id` was loaded from (`None` for an
    /// unknown id and for the built-in).
    pub(super) fn tree_hash(&self, id: &str) -> Option<&str> {
        self.themes.get(id)?.tree_hash.as_deref()
    }

    /// The sources registered under `id`, for serving a stored revision whose tree equals
    /// the folder's.
    pub(super) fn sources_of(&self, id: &str) -> Option<&crate::themes::ThemeSources> {
        self.themes.get(id)
    }

    /// The engine of the fallback revision of the theme requested as `id` (resolved as
    /// [`build_with`](Self::build_with) resolves it), with `stored` as its options: `None`
    /// when that theme holds no fallback.
    pub(crate) fn build_fallback_with(
        &self,
        id: &str,
        stored: &Map<String, JsonValue>,
    ) -> Option<Result<ThemeEngine, ThemeError>> {
        let resolved = self.rendered_id(id);
        let sources = self.fallbacks.get(resolved)?;
        Some(register_engine(
            resolved,
            sources,
            &sources.settings.resolve(resolved, stored),
        ))
    }

    /// The asset at `path` of registered theme `id`, as requested under asset `version`:
    /// the live file, marked current when `version` is the live one; the fallback
    /// revision's file, marked current, when `version` is the fallback's and a fallback is
    /// held (section 4.4: a page the fallback rendered links its own asset version); and
    /// otherwise the live file, not current. `None` when neither has the file.
    pub fn asset_for(&self, id: &str, version: &str, path: &str) -> Option<ServedAsset> {
        let sources = self.themes.get(id)?;
        if let Some(fallback) = self.fallbacks.get(id)
            && fallback.assets.version() == version
            && sources.assets.version() != version
            && let Some(asset) = fallback.assets.get(path)
        {
            return Some(ServedAsset {
                asset: asset.clone(),
                current: true,
            });
        }
        let asset = sources.assets.get(path)?.clone();
        Some(ServedAsset {
            current: sources.assets.version() == version,
            asset,
        })
    }
}
