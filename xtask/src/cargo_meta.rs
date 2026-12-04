//! `cargo metadata --no-deps` for one manifest: its packages' names and versions
//! and the target dir its builds write to. Asking cargo for the target dir (rather
//! than assuming `<crate>/target`) honors `CARGO_TARGET_DIR` and
//! `build.target-dir`, which redirect every crate's output, the excluded ones too.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::cargo_env::CargoEnv;

#[derive(Deserialize)]
pub struct Metadata {
    pub packages: Vec<Package>,
    pub target_directory: PathBuf,
    /// Where cargo keeps intermediate build output (`build.build-dir`). Cargo
    /// reports it since 1.91; it is the target dir unless configured elsewhere.
    #[serde(default)]
    pub build_directory: Option<PathBuf>,
    /// The workspace cargo resolved for the manifest (itself, for a standalone crate). Read by the
    /// nested-checkout guard test only.
    #[cfg(test)]
    pub workspace_root: PathBuf,
}

#[derive(Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// Read by the nested-checkout guard test only.
    #[cfg(test)]
    pub manifest_path: PathBuf,
}

/// Run `cargo metadata --format-version 1 --no-deps` on `manifest`, in its dir.
/// Offline and fast: it reads the declared packages without resolving dependencies.
pub fn read(manifest: &Path) -> Result<Metadata> {
    let dir = manifest
        .parent()
        .context("a manifest path has a parent dir")?;
    read_with(manifest, &CargoEnv::default(), dir)
}

/// [`read`], run in `cwd` with `env`'s overrides on top of this process's
/// environment (they can move the target and build dirs, as can the cargo config
/// files found from `cwd`), as the build that follows runs.
pub fn read_with(manifest: &Path, env: &CargoEnv, cwd: &Path) -> Result<Metadata> {
    let output = env
        .cargo(cwd)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(manifest)
        .output()
        .context("failed to run `cargo metadata`")?;
    if !output.status.success() {
        bail!(
            "`cargo metadata` failed for {}:\n{}",
            manifest.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    serde_json::from_slice(&output.stdout).context("parsing `cargo metadata` JSON")
}
