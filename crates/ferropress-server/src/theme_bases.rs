//! Boot's theme base check (`docs/design/theme-editing.md`, sections 3.3 and 3.4).
//!
//! Every theme folder this server loads is a file theme's **base**. At boot, each folder is
//! checked against the store: a theme's first boot records its first revision and base; new
//! files are recorded as a new base; when this server's files are the newest base, the live
//! revision is rebased onto them (an unedited theme follows its files; a clean merge of live
//! edits publishes through the validation gate; anything else waits for a person while the
//! live revision keeps serving). Missing snapshot bytes are repaired from the folder.
//!
//! It never fails boot: a theme whose check fails is logged and keeps its live revision.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};

use ferropress_core::ports::BlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_plugin_host::PluginHost;
use ferropress_serve::ChromeSnapshot;
use ferropress_serve::themes::gate::GateSite;
use ferropress_serve::themes::stored::{StoredThemes, scan_folders};

/// What the base check renders and stores with.
pub(crate) struct BaseCheck<'a> {
    pub store: Arc<dyn RhypeStore>,
    pub blobs: Arc<dyn BlobStore>,
    /// The plugin host, rendering plugin blocks for the gate as on the public site.
    pub plugins: Arc<PluginHost>,
    /// The live chrome the gate frames pages with.
    pub chrome: ChromeSnapshot,
    pub themes_dir: &'a Path,
    /// This deployment's `--themes-built-at`, in epoch milliseconds.
    pub built_at: Option<i64>,
}

/// Run the base check for every theme folder in the themes dir (module docs). Fails only if
/// the stored theme options the gate renders with cannot be read.
pub(crate) async fn check_theme_bases(check: BaseCheck<'_>) -> Result<()> {
    let theme_values = ferropress_serve::load_theme_values(&check.store)
        .await
        .context("reading the stored theme options for the theme base check")?;
    let site = GateSite {
        store: check.store.clone(),
        custom: check.plugins,
        chrome: check.chrome,
        theme_values,
    };
    let themes = StoredThemes::new(check.store, check.blobs);
    let scan = scan_folders(check.themes_dir);
    // Each result is logged by `check_bases`; a failed folder was logged by the registry.
    themes.check_bases(&scan, check.built_at, &site).await;
    Ok(())
}
