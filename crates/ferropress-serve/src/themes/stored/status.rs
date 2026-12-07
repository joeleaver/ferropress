//! A theme's status, computed and never stored (`docs/design/theme-editing.md`, section
//! 3.4): where its lineage stands against the newest files, and, separately, what the
//! answering instance's own folder is.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::RwLock;

use super::StoredThemes;
use super::boot::FolderScan;
use super::error::Result;
use super::rebase::pending_of;
use super::records::Origin;
use super::tree::Tree;

/// Where a theme's lineage stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineageStatus {
    /// A deploy's rebase is pending (section 3.4, step 4).
    Conflict,
    /// The live revision sits on the newest base.
    Current,
    /// The live revision sits on another base, with no rebase pending (the newest files are
    /// an image whose rebase has not run yet).
    Behind,
}

/// What this instance's own folder is for a file theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalFiles {
    /// The folder is the theme's newest base.
    Newest,
    /// The folder is another recorded base: an older image, or a deploy of exactly an
    /// earlier tree (section 3.4, step 5). The admin offers "rebase onto these files".
    Older { base_hash: String },
    /// This instance has no folder for the theme (section 3.4, step 6).
    Missing,
    /// The folder no longer loads (section 3.4, step 6), with the loader's error.
    FailsToLoad { error: String },
    /// The folder has the id of a store-owned theme, so it is skipped (Q10).
    ShadowedByStore { dir: PathBuf },
}

/// What this instance's themes dir holds, by theme id: kept from the boot scan (and each
/// theme-development reload), so a status read can say what the answering instance's own
/// files are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalThemes {
    folders: BTreeMap<String, LocalFolder>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LocalFolder {
    Loaded { base_hash: String, dir: PathBuf },
    Failed { error: String },
}

impl LocalThemes {
    /// The folders of `scan`. A failed folder whose manifest names no readable id cannot be
    /// tied to a theme, so it is only in the boot log.
    pub fn from_scan(scan: &FolderScan) -> Self {
        let mut folders = BTreeMap::new();
        for folder in &scan.failed {
            if let Some(id) = &folder.theme_id {
                folders.insert(
                    id.clone(),
                    LocalFolder::Failed {
                        error: folder.error.clone(),
                    },
                );
            }
        }
        for folder in &scan.loaded {
            folders.insert(
                folder.theme_id.clone(),
                LocalFolder::Loaded {
                    base_hash: Tree::of_files(&folder.files).hash(),
                    dir: folder.dir.clone(),
                },
            );
        }
        Self { folders }
    }

    /// The theme ids this instance's themes dir holds a folder for (one that loads or one
    /// whose manifest names an id but fails to load), in id order.
    pub fn theme_ids(&self) -> impl Iterator<Item = &str> {
        self.folders.keys().map(String::as_str)
    }

    /// Whether this instance's themes dir holds a folder for `theme_id`, one that loads or
    /// one whose manifest names that id but fails to load.
    pub fn has_folder(&self, theme_id: &str) -> bool {
        self.folders.contains_key(theme_id)
    }

    /// This instance's folder's base hash for `theme_id`, if it has one that loads.
    pub fn base_hash(&self, theme_id: &str) -> Option<&str> {
        match self.folders.get(theme_id)? {
            LocalFolder::Loaded { base_hash, .. } => Some(base_hash),
            LocalFolder::Failed { .. } => None,
        }
    }
}

/// The [`LocalThemes`] of this instance's latest folder scan, shared between the base check,
/// which scans the themes dir at boot and after each theme-development reload and
/// [`replace`](Self::replace)s it, and every status reader, which takes the
/// [`current`](Self::current) scan instead of scanning the folders again. Clones share one
/// value. Empty until the first scan.
#[derive(Debug, Clone, Default)]
pub struct LocalThemesHandle {
    current: Arc<RwLock<Arc<LocalThemes>>>,
}

impl LocalThemesHandle {
    /// The latest scan's folders.
    pub fn current(&self) -> Arc<LocalThemes> {
        Arc::clone(&self.current.read())
    }

    /// Keep `local`, a new scan's folders, in place of the last.
    pub fn replace(&self, local: LocalThemes) {
        *self.current.write() = Arc::new(local);
    }
}

/// A theme's computed status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeStatus {
    pub origin: Origin,
    /// Whether the live tree differs from its base (a file theme with live edits). A
    /// store-owned theme has no base and is never "customized".
    pub customized: bool,
    /// `None` for a store-owned theme, which never rebases.
    pub lineage: Option<LineageStatus>,
    /// What the answering instance's folder is: `None` for a store-owned theme with no
    /// folder of its id here.
    pub local: Option<LocalFiles>,
}

impl StoredThemes {
    /// The status of `theme_id` as answered by the instance whose folders are `local`, or
    /// `None` if the theme has no stored lineage.
    pub async fn status(&self, theme_id: &str, local: &LocalThemes) -> Result<Option<ThemeStatus>> {
        let Some(state) = self.state(theme_id).await? else {
            return Ok(None);
        };
        let live = self.revision(theme_id, state.live).await?;
        let folder = local.folders.get(theme_id);
        if state.origin == Origin::Store {
            return Ok(Some(ThemeStatus {
                origin: Origin::Store,
                customized: false,
                lineage: None,
                local: match folder {
                    Some(LocalFolder::Loaded { dir, .. }) => {
                        Some(LocalFiles::ShadowedByStore { dir: dir.clone() })
                    }
                    _ => None,
                },
            }));
        }
        let lineage = if pending_of(&state)?.is_some() {
            LineageStatus::Conflict
        } else if live.base_hash == state.newest_base {
            LineageStatus::Current
        } else {
            LineageStatus::Behind
        };
        let local = match folder {
            None => LocalFiles::Missing,
            Some(LocalFolder::Failed { error }) => LocalFiles::FailsToLoad {
                error: error.clone(),
            },
            Some(LocalFolder::Loaded { base_hash, .. }) if *base_hash == state.newest_base => {
                LocalFiles::Newest
            }
            Some(LocalFolder::Loaded { base_hash, .. }) => LocalFiles::Older {
                base_hash: base_hash.clone(),
            },
        };
        Ok(Some(ThemeStatus {
            origin: Origin::Files,
            customized: live.tree_hash != live.base_hash,
            lineage: Some(lineage),
            local: Some(local),
        }))
    }
}
