//! The theme base check (`docs/design/theme-editing.md`, sections 3.3, 3.4 and 3.8).
//!
//! Every theme folder this server loads is a file theme's **base**. Each folder is checked
//! against the store: a theme's first boot records its first revision and base; new files are
//! recorded as a new base; when this server's files are the newest base, the live revision is
//! rebased onto them (an unedited theme follows its files; a clean merge of live edits
//! publishes through the validation gate; anything else waits for a person while the live
//! revision keeps serving). Missing snapshot bytes are repaired from the folder.
//!
//! It runs once at boot, and in theme development mode again after every reload of the themes
//! dir ([`watch_reloads`]), so a change on disk is a new base and the rebase runs on it. Each
//! run keeps the folders it scanned in the [`LocalThemesHandle`] the HTTP state shares, so a
//! theme's status answers what this server's own files are without scanning them again.
//!
//! It never fails boot over a theme: a theme whose check fails is logged and keeps its live
//! revision. In theme development mode a failed check is retried until it passes.
//!
//! A folder the server failed to check (its smoke renders stalled, or the render queue was
//! full, through every retry: the host's failure, not the folder's) is neither served nor
//! checked, and is tried again until the host recovers, in any mode ([`retry_host_failures`]):
//! the themes dir is scanned again, so the folder serves (the configured theme instead of the
//! default, if it is that one), and the base check runs on it.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::sync::Notify;

use ferropress_core::ports::BlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_http::AppState;
use ferropress_plugin_host::PluginHost;
use ferropress_serve::themes::gate::GateSite;
use ferropress_serve::themes::recheck::{Backoff, recheck_after_reloads, retry_until_passes};
use ferropress_serve::themes::stored::{
    LocalThemes, LocalThemesHandle, StoredThemes, scan_folders,
};
use ferropress_serve::{ChromeSnapshot, ThemeHandle};

/// What the base check renders and stores with.
pub(crate) struct BaseCheck {
    pub store: Arc<dyn RhypeStore>,
    pub blobs: Arc<dyn BlobStore>,
    /// The plugin host, rendering plugin blocks for the gate as on the public site.
    pub plugins: Arc<PluginHost>,
    pub themes_dir: PathBuf,
    /// This deployment's `--themes-built-at`, in epoch milliseconds.
    pub built_at: Option<i64>,
    /// Where each run keeps the folders it scanned, for status readers (the HTTP state's
    /// `local_themes`).
    pub local: LocalThemesHandle,
}

/// What one run of the base check found.
#[derive(Debug, Default)]
pub(crate) struct Checked {
    /// The themes whose check failed (each logged by `check_bases`): they keep their live
    /// revision until a later check passes.
    pub failed: Vec<String>,
    /// Whether the server failed to check some folder, so it was not checked
    /// ([`FolderScan::host_failed`](ferropress_serve::themes::stored::FolderScan::host_failed)).
    pub host_failed: bool,
}

impl Checked {
    /// Whether every theme's check passed and every folder was checked.
    pub(crate) fn passed(&self) -> bool {
        self.failed.is_empty() && !self.host_failed
    }
}

impl BaseCheck {
    /// Check every theme folder in the themes dir (module docs), with `chrome` the live chrome
    /// the gate frames pages with, and keep the scan in [`local`](Self::local). Fails only if
    /// the stored theme options the gate renders with cannot be read; a theme whose own check
    /// failed is listed in [`Checked::failed`].
    pub(crate) async fn run(&self, chrome: ChromeSnapshot) -> Result<Checked> {
        // The scan smoke-renders every folder, which can take half a minute per folder while
        // the host stalls: off the async runtime.
        let dir = self.themes_dir.clone();
        let scan = tokio::task::spawn_blocking(move || scan_folders(&dir))
            .await
            .context("scanning the themes dir for the theme base check")?;
        self.local.replace(LocalThemes::from_scan(&scan));
        let theme_values = ferropress_serve::load_theme_values(&self.store)
            .await
            .context("reading the stored theme options for the theme base check")?;
        let site = GateSite {
            store: self.store.clone(),
            custom: self.plugins.clone(),
            chrome,
            theme_values,
        };
        let themes = StoredThemes::new(self.store.clone(), self.blobs.clone());
        // Each result is logged by `check_bases`; a failed folder was logged by the registry.
        let failed = themes
            .check_bases(&scan, self.built_at, &site)
            .await
            .into_iter()
            .filter(|(_, result)| result.is_err())
            .map(|(theme_id, _)| theme_id)
            .collect();
        Ok(Checked {
            failed,
            host_failed: scan.host_failed(),
        })
    }
}

/// Scan the themes dir of `check` again into `theme` if the server failed to check some
/// folder there, then run `check` with the chrome `app` serves. Returns the check's result,
/// and whether no folder is left that the server failed to check, in the registry or the
/// check's own scan.
async fn retry_folders_and_check(
    check: &BaseCheck,
    theme: &ThemeHandle,
    app: &AppState,
) -> (Result<Checked>, bool) {
    // The re-scan smoke-renders every folder: off the async runtime.
    let (registry, dir) = (theme.clone(), check.themes_dir.clone());
    let registry_clear =
        match tokio::task::spawn_blocking(move || registry.retry_host_failed_folders(&dir)).await {
            Ok(clear) => clear,
            Err(e) => {
                tracing::error!(error = %e, "scanning the themes dir again failed");
                false
            }
        };
    let checked = check.run(app.chrome()).await;
    let clear = registry_clear && checked.as_ref().map_or(true, |c| !c.host_failed);
    (checked, clear)
}

/// Outside theme development mode: when the server failed to check some theme folder at boot
/// (`theme`'s registry, or the boot check's scan), scan the themes dir again and run the
/// base check, with backoff up to a minute, until it checks every folder. Ends then. A
/// theme's own check failure is logged, as at boot, and not retried.
pub(crate) fn retry_host_failures(check: BaseCheck, theme: ThemeHandle, app: AppState) {
    let check = Arc::new(check);
    retry_until_passes(Backoff::default(), move || {
        let (check, theme, app) = (Arc::clone(&check), theme.clone(), app.clone());
        async move {
            match retry_folders_and_check(&check, &theme, &app).await {
                (Ok(_), clear) => clear,
                (Err(e), _) => {
                    tracing::warn!(error = %e, "the theme base check failed");
                    false
                }
            }
        }
    });
}

/// Theme development mode: run `check` again after every reload of the themes dir, which the
/// theme watcher signals on `reloaded`, with the chrome `app` serves at that moment. One check
/// runs at a time, and a check that failed (any theme's, or reading the theme options) is
/// retried with backoff until it passes ([`recheck_after_reloads`]), and so is one the
/// server failed to check some folder for, scanning the themes dir into `theme` again first.
/// `failed_at_start`: the boot check failed, so it is retried without waiting for a reload.
/// Runs for the life of the process.
pub(crate) fn watch_reloads(
    check: BaseCheck,
    theme: ThemeHandle,
    app: AppState,
    reloaded: Arc<Notify>,
    failed_at_start: bool,
) {
    let check = Arc::new(check);
    recheck_after_reloads(reloaded, Backoff::default(), failed_at_start, move || {
        let (check, theme, app) = (Arc::clone(&check), theme.clone(), app.clone());
        async move {
            match retry_folders_and_check(&check, &theme, &app).await {
                (Ok(checked), true) if checked.failed.is_empty() => true,
                (Ok(checked), clear) => {
                    tracing::warn!(
                        themes = ?checked.failed,
                        server_failed_to_check_folders = !clear,
                        "--theme-dev: the theme base check failed for some themes"
                    );
                    false
                }
                (Err(e), _) => {
                    tracing::warn!(
                        error = %e,
                        "--theme-dev: the theme base check after a reload failed"
                    );
                    false
                }
            }
        }
    });
}
