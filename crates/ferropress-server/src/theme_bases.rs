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

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::sync::Notify;

use ferropress_core::ports::BlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_http::AppState;
use ferropress_plugin_host::PluginHost;
use ferropress_serve::ChromeSnapshot;
use ferropress_serve::themes::gate::GateSite;
use ferropress_serve::themes::recheck::{Backoff, recheck_after_reloads};
use ferropress_serve::themes::stored::{
    LocalThemes, LocalThemesHandle, StoredThemes, scan_folders,
};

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
}

impl BaseCheck {
    /// Check every theme folder in the themes dir (module docs), with `chrome` the live chrome
    /// the gate frames pages with, and keep the scan in [`local`](Self::local). Fails only if
    /// the stored theme options the gate renders with cannot be read; a theme whose own check
    /// failed is listed in [`Checked::failed`].
    pub(crate) async fn run(&self, chrome: ChromeSnapshot) -> Result<Checked> {
        let scan = scan_folders(&self.themes_dir);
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
        Ok(Checked { failed })
    }
}

/// Theme development mode: run `check` again after every reload of the themes dir, which the
/// theme watcher signals on `reloaded`, with the chrome `app` serves at that moment. One check
/// runs at a time, and a check that failed (any theme's, or reading the theme options) is
/// retried with backoff until it passes ([`recheck_after_reloads`]). Runs for the life of the
/// process.
pub(crate) fn watch_reloads(check: BaseCheck, app: AppState, reloaded: Arc<Notify>) {
    let check = Arc::new(check);
    recheck_after_reloads(reloaded, Backoff::default(), move || {
        let (check, app) = (Arc::clone(&check), app.clone());
        async move {
            match check.run(app.chrome()).await {
                Ok(checked) if checked.failed.is_empty() => true,
                Ok(checked) => {
                    tracing::warn!(
                        themes = ?checked.failed,
                        "--theme-dev: the theme base check failed for some themes"
                    );
                    false
                }
                Err(e) => {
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
