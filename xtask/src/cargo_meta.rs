//! `cargo metadata --no-deps` for one manifest: its packages' names and versions
//! and the target dir its builds write to. Asking cargo for the target dir (rather
//! than assuming `<crate>/target`) honors `CARGO_TARGET_DIR` and
//! `build.target-dir`, which redirect every crate's output, the excluded ones too.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::path_remap::CargoEnv;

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

/// Run `cargo metadata --format-version 1 --no-deps` on `manifest`. Offline and
/// fast: it reads the declared packages without resolving dependencies.
pub fn read(manifest: &Path) -> Result<Metadata> {
    read_with(manifest, &CargoEnv::default())
}

/// [`read`], with `env`'s overrides on top of this process's environment (they can
/// move the target and build dirs).
pub fn read_with(manifest: &Path, env: &CargoEnv) -> Result<Metadata> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let mut command = Command::new(cargo);
    env.apply(&mut command);
    let output = command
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
