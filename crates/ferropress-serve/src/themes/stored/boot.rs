//! The base check at boot (`docs/design/theme-editing.md`, sections 3.3 and 3.4): for every
//! file theme this instance's themes dir holds, record its base and act on it.
//!
//! 1. **First boot of a theme** (no `ThemeState`): create the state, revision 1 (a `deploy`
//!    of the folder) and the base record, in one transaction. The unique `theme_id` means
//!    two instances booting together cannot both create revision 1: the loser re-reads.
//! 2. **A base never seen before:** record it, snapshotting its bytes. It becomes the
//!    newest base in the same transaction (deploy order is first-boot order), unless both it
//!    and the newest carry a build stamp and its stamp is older (Q11).
//! 3. **A base seen before:** it does not become newest again on its own, unless both carry
//!    a stamp and its stamp is newer. Its snapshot bytes are repaired.
//! 4. **When this folder is the newest base**, run the deploy's rebase ([`RebaseOutcome`]).
//!    Otherwise (an older image restarting, a deploy of exactly an earlier tree) do nothing
//!    more: the instance serves the live revision from the store.
//!
//! A folder whose id is a **store-owned** theme's (a fork, an import, a deleted one whose id
//! stays reserved) is skipped with a warning, and the stored theme stays (Q10). Every write
//! is guarded on the theme's `ThemeState.rev`; a lost guard re-reads and decides again.
//!
//! Serving is not done here: after this check, the registry serves each theme's live
//! revision (section 2.5).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ferropress_render_form::DEFAULT_THEME;
use ferropress_theme::SandboxLimits;
use serde_json::json;

use super::bases::Guarded;
use super::error::{Result, StoredThemeError};
use super::rebase::RebaseOutcome;
use super::records::{Origin, Revision, Source, ThemeBase};
use super::revisions::{NewLineage, RevisionMeta};
use super::tree::{Tree, sha256_hex};
use super::{StoredThemes, now_ms};
use crate::themes::files::{MANIFEST, ThemeFiles};
use crate::themes::gate::GateSite;
use crate::themes::load::load_theme_detailed_within;

/// How many times the base check re-reads after another instance moved the theme under
/// it.
const MAX_ATTEMPTS: u32 = 16;

/// A theme folder that loaded: its id and display name as its manifest gives them, and its
/// tree.
#[derive(Debug, Clone)]
pub struct FolderTheme {
    pub theme_id: String,
    pub name: String,
    pub dir: PathBuf,
    pub files: ThemeFiles,
}

/// What this instance found in its themes dir.
#[derive(Debug, Clone, Default)]
pub struct FolderScan {
    /// The folders that loaded, one per id (the first, in folder order, as the registry).
    pub loaded: Vec<FolderTheme>,
    /// The folders that hold a manifest but do not load: the folder, the id its manifest
    /// names if it can be read, and the loader's error (section 3.4, step 6).
    pub failed: Vec<FailedFolder>,
}

impl FolderScan {
    /// Whether the server failed to check some folder ([`FailedFolder::host`]), so a later
    /// scan may load it.
    pub fn host_failed(&self) -> bool {
        self.failed.iter().any(|f| f.host)
    }
}

/// A theme folder that does not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedFolder {
    pub dir: PathBuf,
    pub theme_id: Option<String>,
    pub error: String,
    /// Whether the server failed to check it rather than the folder failing on its own
    /// account: its smoke renders failed on the host's account through every retry
    /// ([`crate::themes::host_retry`]). Nothing is known against it, and it may well load
    /// when scanned again.
    pub host: bool,
}

/// Scan `dir` for theme folders the way the registry does (sorted, the first folder with an
/// id wins, the built-in's id is never a folder's), loading each through the same validating
/// loader. Never fails: an unreadable dir is an empty scan, as for the registry.
pub fn scan_folders(dir: &Path) -> FolderScan {
    scan_folders_within(dir, SandboxLimits::default())
}

/// [`scan_folders`], smoke-rendering under `limits` (a zero wall-clock limit stalls every
/// render).
pub(crate) fn scan_folders_within(dir: &Path, limits: SandboxLimits) -> FolderScan {
    let mut scan = FolderScan::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return scan;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir() && p.join(MANIFEST).exists())
        .collect();
    subdirs.sort();
    let mut seen = std::collections::BTreeSet::from([DEFAULT_THEME.to_owned()]);
    for sub in subdirs {
        let files = match ThemeFiles::read_dir(&sub) {
            Ok(files) => files,
            Err(error) => {
                scan.failed.push(FailedFolder {
                    theme_id: manifest_id(&sub),
                    dir: sub,
                    error,
                    host: false,
                });
                continue;
            }
        };
        match load_theme_detailed_within(files.clone(), limits.clone()) {
            Ok(loaded) => {
                if seen.insert(loaded.id.clone()) {
                    scan.loaded.push(FolderTheme {
                        theme_id: loaded.id,
                        name: loaded.sources.label,
                        dir: sub,
                        files,
                    });
                }
            }
            Err(error) => scan.failed.push(FailedFolder {
                theme_id: manifest_id(&sub),
                dir: sub,
                error: error.message,
                host: error.host,
            }),
        }
    }
    scan
}

/// The id a folder's manifest names, if the manifest can be read that far.
fn manifest_id(dir: &Path) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct IdOnly {
        id: String,
    }
    let text = std::fs::read_to_string(dir.join(MANIFEST)).ok()?;
    toml::from_str::<IdOnly>(&text).ok().map(|m| m.id)
}

/// What the base check did for one folder.
#[derive(Debug, Clone, PartialEq)]
pub enum BootAction {
    /// The theme's first boot: its lineage starts with this `deploy` revision 1.
    Created(Box<Revision>),
    /// The folder is the newest base; the deploy's rebase did this.
    Rebased(RebaseOutcome),
    /// The folder is not the newest base: nothing shared changed (beyond recording it and
    /// repairing its bytes).
    Older,
    /// A store-owned theme has this id: the folder is skipped and the stored theme stays
    /// (Q10).
    ShadowedByStore,
}

/// The base check's result for one folder.
#[derive(Debug, Clone, PartialEq)]
pub struct BootReport {
    pub theme_id: String,
    /// The folder's tree hash: this instance's base for the theme.
    pub base_hash: String,
    /// Whether this boot recorded the base for the first time.
    pub recorded: bool,
    /// How many of the base's snapshot blobs this boot wrote because they were missing.
    pub repaired_blobs: usize,
    pub action: BootAction,
}

/// Every file of `files`, by its SHA-256.
pub(super) fn bytes_by_sha(files: &ThemeFiles) -> BTreeMap<String, Vec<u8>> {
    files
        .paths()
        .map(|p| {
            let body = files.get(p).expect("a listed path is in the tree");
            (sha256_hex(body), body.to_vec())
        })
        .collect()
}

impl StoredThemes {
    /// The base check for each loaded folder of `scan` (module docs), in folder order.
    /// `built_at` is this deployment's build stamp (`--themes-built-at`), if it passes one.
    ///
    /// A theme whose check fails (the store is unreachable, a record is malformed) is
    /// logged and reported as an error in its slot, and the others go on: boot never fails
    /// because of a theme.
    pub async fn check_bases(
        &self,
        scan: &FolderScan,
        built_at: Option<i64>,
        site: &GateSite,
    ) -> Vec<(String, Result<BootReport>)> {
        let mut out = Vec::with_capacity(scan.loaded.len());
        for folder in &scan.loaded {
            let result = self.check_base(folder, built_at, site).await;
            match &result {
                Ok(report) => tracing::info!(
                    theme = %folder.theme_id,
                    base = %report.base_hash,
                    recorded = report.recorded,
                    repaired_blobs = report.repaired_blobs,
                    action = ?action_name(&report.action),
                    "checked the theme's file base"
                ),
                Err(e) => tracing::error!(
                    theme = %folder.theme_id,
                    dir = %folder.dir.display(),
                    error = %e,
                    "checking the theme's file base failed; the live revision keeps serving"
                ),
            }
            out.push((folder.theme_id.clone(), result));
        }
        out
    }

    /// The base check for one folder (module docs).
    pub async fn check_base(
        &self,
        folder: &FolderTheme,
        built_at: Option<i64>,
        site: &GateSite,
    ) -> Result<BootReport> {
        let tree = Tree::of_files(&folder.files);
        let hash = tree.hash();
        let bytes = bytes_by_sha(&folder.files);
        let mut recorded = false;
        let mut repaired_blobs = 0;
        let report = |recorded, repaired_blobs, action| BootReport {
            theme_id: folder.theme_id.clone(),
            base_hash: hash.clone(),
            recorded,
            repaired_blobs,
            action,
        };
        for _ in 0..MAX_ATTEMPTS {
            let Some(state) = self.state(&folder.theme_id).await? else {
                match self.first_boot(folder, &tree, built_at).await {
                    Ok(revision) => {
                        return Ok(report(true, 0, BootAction::Created(Box::new(revision))));
                    }
                    // Another instance created it first: re-read and check its base.
                    Err(StoredThemeError::Conflict(_)) => continue,
                    Err(e) => return Err(e),
                }
            };
            if state.origin == Origin::Store {
                tracing::warn!(
                    theme = %folder.theme_id,
                    dir = %folder.dir.display(),
                    "a theme folder has the id of a store-owned theme; the folder is skipped \
                     and the stored theme stays"
                );
                return Ok(report(false, 0, BootAction::ShadowedByStore));
            }
            let base = match self.base(&hash).await? {
                None => {
                    let newest = match (built_at, state.newest_built_at) {
                        (Some(ours), Some(newest)) if ours != newest => ours > newest,
                        _ => true,
                    };
                    let outcome = self
                        .record_base(&state, &tree, built_at, newest, &bytes)
                        .await?;
                    recorded |= outcome == Guarded::Committed;
                    // Re-read either way: the state moved (ours or another instance's write).
                    continue;
                }
                Some(base) if base.theme_id != folder.theme_id => {
                    return Err(StoredThemeError::corrupt(format!(
                        "base {hash} of {} is recorded for theme {}",
                        folder.theme_id, base.theme_id
                    )));
                }
                Some(base) => base,
            };
            repaired_blobs += self.repair_base_bytes(&base, &bytes).await?;
            if state.newest_base != hash {
                let newer = matches!(
                    (built_at, state.newest_built_at),
                    (Some(ours), Some(newest)) if ours > newest
                );
                if !newer {
                    return Ok(report(recorded, repaired_blobs, BootAction::Older));
                }
                let stamp = built_at.expect("only a stamped base is newer");
                // Committed or lost, the state moved: re-read it.
                self.promote_base(&state, &base, stamp).await?;
                continue;
            }
            let outcome = self
                .rebase_at_boot(&folder.theme_id, &base, &folder.files, site)
                .await?;
            if outcome == RebaseOutcome::NotNewest {
                // A newer base was recorded between our read and the rebase's.
                continue;
            }
            return Ok(report(
                recorded,
                repaired_blobs,
                BootAction::Rebased(outcome),
            ));
        }
        Err(StoredThemeError::Conflict(format!(
            "{} kept moving while its base was checked ({MAX_ATTEMPTS} attempts)",
            folder.theme_id
        )))
    }

    /// A theme's first boot: its `ThemeState`, revision 1 (a `deploy` of the folder) and its
    /// first base, in one transaction.
    async fn first_boot(
        &self,
        folder: &FolderTheme,
        tree: &Tree,
        built_at: Option<i64>,
    ) -> Result<Revision> {
        let now = now_ms();
        let hash = tree.hash();
        let mut meta = RevisionMeta::system(Source::Deploy, &hash, "First boot");
        meta.deploy = Some(json!({ "base_hash": hash, "first_boot_at": now, "merged": false }));
        let lineage = NewLineage {
            theme_id: folder.theme_id.clone(),
            origin: Origin::Files,
            name: folder.name.clone(),
            meta,
            newest_built_at: built_at,
        };
        let base = ThemeBase {
            id: ferropress_core::value::ObjectId(0),
            tree_hash: hash,
            theme_id: folder.theme_id.clone(),
            tree: tree.clone(),
            first_seen: now,
            newest_since: Some(now),
            built_at,
        };
        let (_, revision) = self
            .create_lineage_with(&lineage, &folder.files, Some(&base))
            .await?;
        Ok(revision)
    }
}

/// A short name for a boot action, for the log.
fn action_name(action: &BootAction) -> &'static str {
    match action {
        BootAction::Created(_) => "created",
        BootAction::Older => "older files",
        BootAction::ShadowedByStore => "shadowed by a store-owned theme",
        BootAction::Rebased(RebaseOutcome::UpToDate) => "up to date",
        BootAction::Rebased(RebaseOutcome::NotNewest) => "not newest",
        BootAction::Rebased(RebaseOutcome::AlreadyPending) => "rebase already pending",
        BootAction::Rebased(RebaseOutcome::Published { .. }) => "published a deploy revision",
        BootAction::Rebased(RebaseOutcome::Held(_)) => "rebase pending",
    }
}
