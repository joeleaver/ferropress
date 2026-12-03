//! Guard: every crate the xtask build commands compile outside the host workspace
//! (`dist`, `build-islands`, `build-admin`, `build-plugins`, ...) must resolve ITS
//! OWN workspace even when the checkout is nested inside another Cargo workspace,
//! as an agent worktree at `.claude/worktrees/<name>` is.
//!
//! Why this can break: the root manifest's `exclude` only stops cargo's upward
//! search for the root that lists it. Past an excluded directory the search goes on
//! to the OUTER workspace, which knows nothing of the exclusion, so a crate without
//! its own `[workspace]` table fails with "believes it's in a workspace when it's
//! not". The test copies the working tree under a fake outer workspace and asks
//! cargo which workspace each excluded crate resolves.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::cargo_meta;

/// The crate directories the root manifest `exclude`s, with a plain directory such
/// as `plugins` expanded to the crates inside it. Returned relative to `root`.
fn excluded_crates(root: &Path) -> Result<Vec<PathBuf>> {
    let manifest: toml::Value = toml::from_str(&std::fs::read_to_string(root.join("Cargo.toml"))?)?;
    let exclude = manifest
        .get("workspace")
        .and_then(|w| w.get("exclude"))
        .and_then(|e| e.as_array())
        .context("root Cargo.toml has no workspace.exclude")?;
    let mut crates = Vec::new();
    for entry in exclude {
        let rel = PathBuf::from(entry.as_str().context("exclude entry is not a string")?);
        if root.join(&rel).join("Cargo.toml").is_file() {
            crates.push(rel);
            continue;
        }
        for child in std::fs::read_dir(root.join(&rel))? {
            let child = child?.path();
            if child.join("Cargo.toml").is_file() {
                crates.push(rel.join(child.file_name().context("child without a name")?));
            }
        }
    }
    crates.sort();
    Ok(crates)
}

/// Copy every tracked or not-yet-committed (but not ignored) file of the repo.
fn copy_tree(root: &Path, dest: &Path) -> Result<()> {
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
        std::fs::copy(&from, &to)?;
    }
    Ok(())
}

#[test]
fn excluded_crates_resolve_their_own_workspace_when_nested() -> Result<()> {
    let root = crate::repo_root()?;
    let tmp = tempfile::tempdir()?;
    // The outer workspace, like the main checkout around `.claude/worktrees/*`.
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\nmembers = []\n")?;
    let nested = tmp.path().join(".claude/worktrees/nested");
    copy_tree(&root, &nested)?;

    let crates = excluded_crates(&nested)?;
    assert!(
        crates.len() >= 8,
        "expected the islands, admin, bridge, form-view, xtask and plugin crates, got {crates:?}"
    );
    let canon = |p: &Path| p.canonicalize().expect("canonicalize");
    for rel in &crates {
        let dir = nested.join(rel);
        let meta = cargo_meta::read(&dir.join("Cargo.toml"))
            .with_context(|| format!("{} must resolve from a nested checkout", rel.display()))?;
        assert_eq!(
            canon(&meta.workspace_root),
            canon(&dir),
            "{} resolved the wrong workspace root",
            rel.display()
        );
    }
    // The host workspace itself resolves the nested root, not the outer one.
    let meta = cargo_meta::read(&nested.join("Cargo.toml"))?;
    assert_eq!(canon(&meta.workspace_root), canon(&nested));
    Ok(())
}
