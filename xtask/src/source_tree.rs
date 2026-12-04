//! Copying the checkout's source tree to another path, for the checks that build or
//! resolve it from somewhere else: the release reproducibility check
//! ([`crate::dist_repro`]) and the nested-workspace guard test.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Copy every tracked or not-yet-committed (but not ignored) file of the repo at
/// `root` into `dest`. Build output, `dist/` dirs and anything else `.gitignore`
/// names stay behind, so the copy is what a fresh checkout of the working tree
/// would hold.
pub fn copy_checkout(root: &Path, dest: &Path) -> Result<()> {
    let out = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root)
        .output()
        .context("running git ls-files")?;
    if !out.status.success() {
        bail!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    for rel in out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let rel = Path::new(std::str::from_utf8(rel)?);
        let from = root.join(rel);
        if !from.is_file() {
            continue; // deleted in the working tree
        }
        let to = dest.join(rel);
        std::fs::create_dir_all(to.parent().context("file without a parent")?)?;
        std::fs::copy(&from, &to)
            .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    }
    Ok(())
}
