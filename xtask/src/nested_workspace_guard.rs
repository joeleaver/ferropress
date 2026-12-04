//! Guard: every crate the xtask build commands compile outside the host workspace
//! (`dist`, `build-islands`, `build-admin`, `build-plugins`, ...) must resolve the
//! workspace it belongs to even when the checkout is nested inside another Cargo
//! workspace, as an agent worktree at `.claude/worktrees/<name>` is. That is the
//! crate itself for one with its own `[workspace]` table (the islands, xtask, each
//! plugin), and `crates/` for the admin wasm workspace's members.
//!
//! Why this can break: the root manifest's `exclude` only stops cargo's upward
//! search for the root that lists it. Past an excluded directory the search goes on
//! to the OUTER workspace, which knows nothing of the exclusion, so a crate that no
//! nearer workspace claims fails with "believes it's in a workspace when it's not".
//! The test copies the working tree under a fake outer workspace and asks cargo
//! which workspace each excluded crate resolves.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{cargo_meta, source_tree};

/// The admin wasm workspace's root manifest, relative to the repo root.
const ADMIN_WORKSPACE: &str = "crates/Cargo.toml";

/// The crate directories the root manifest `exclude`s, with a plain directory such
/// as `plugins` expanded to the crates inside it. Returned relative to `root`. An
/// entry that does not exist in the checkout (a build output dir such as
/// `crates/target`) has no crates.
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
        if !root.join(&rel).is_dir() {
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

/// The members the admin wasm workspace lists, as crate dirs relative to `root`.
fn admin_workspace_members(root: &Path) -> Result<Vec<PathBuf>> {
    let manifest: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.join(ADMIN_WORKSPACE))?)?;
    let base = Path::new(ADMIN_WORKSPACE)
        .parent()
        .context("workspace manifest without a parent")?;
    manifest
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(|m| m.as_array())
        .context("crates/Cargo.toml has no workspace.members")?
        .iter()
        .map(|m| Ok(base.join(m.as_str().context("member is not a string")?)))
        .collect()
}

/// The workspace root `rel` (an excluded crate) must resolve, relative to `root`:
/// itself if its manifest has a `[workspace]` table, else the admin wasm
/// workspace if that lists it. Anything else is unclaimed, so cargo would go on
/// to an outer workspace.
fn expected_root(root: &Path, rel: &Path, admin_members: &[PathBuf]) -> Result<PathBuf> {
    let manifest: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.join(rel).join("Cargo.toml"))?)?;
    if manifest.get("workspace").is_some() {
        return Ok(rel.to_path_buf());
    }
    if admin_members.iter().any(|m| m == rel) {
        return Ok(Path::new(ADMIN_WORKSPACE)
            .parent()
            .context("workspace manifest without a parent")?
            .to_path_buf());
    }
    bail!(
        "{} is excluded from the host workspace but neither has its own [workspace] table \
         nor is a member of {ADMIN_WORKSPACE}",
        rel.display()
    )
}

#[test]
fn excluded_crates_resolve_their_own_workspace_when_nested() -> Result<()> {
    let root = crate::repo_root()?;
    let tmp = tempfile::tempdir()?;
    // The outer workspace, like the main checkout around `.claude/worktrees/*`.
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\nmembers = []\n")?;
    let nested = tmp.path().join(".claude/worktrees/nested");
    source_tree::copy_checkout(&root, &nested)?;

    let crates = excluded_crates(&nested)?;
    assert!(
        crates.len() >= 8,
        "expected the islands, admin, bridge, form-view, xtask and plugin crates, got {crates:?}"
    );
    let admin_members = admin_workspace_members(&nested)?;
    let canon = |p: &Path| p.canonicalize().expect("canonicalize");
    for rel in &crates {
        let expected = nested.join(expected_root(&nested, rel, &admin_members)?);
        let meta = cargo_meta::read(&nested.join(rel).join("Cargo.toml"))
            .with_context(|| format!("{} must resolve from a nested checkout", rel.display()))?;
        assert_eq!(
            canon(&meta.workspace_root),
            canon(&expected),
            "{} resolved the wrong workspace root",
            rel.display()
        );
    }
    // The admin wasm workspace and the host workspace each resolve themselves, not
    // the outer one.
    let meta = cargo_meta::read(&nested.join(ADMIN_WORKSPACE))?;
    assert_eq!(canon(&meta.workspace_root), canon(&nested.join("crates")));
    let meta = cargo_meta::read(&nested.join("Cargo.toml"))?;
    assert_eq!(canon(&meta.workspace_root), canon(&nested));

    // Every host workspace member resolves the host workspace from its OWN
    // manifest too. A host crate under `crates/` sits inside the admin wasm
    // workspace's root, so unless `crates/Cargo.toml` excludes it, cargo run on its
    // manifest or in its dir resolves THAT workspace and fails (builds from the
    // repo root still work, which is why nothing else would notice).
    assert!(
        meta.packages.len() >= 10,
        "expected the host workspace's members, got {} packages",
        meta.packages.len()
    );
    for package in &meta.packages {
        let resolved = cargo_meta::read(&package.manifest_path).with_context(|| {
            format!(
                "host workspace member {} must resolve from its own manifest; is it \
                 missing from the `exclude` list in {ADMIN_WORKSPACE}?",
                package.name
            )
        })?;
        assert_eq!(
            canon(&resolved.workspace_root),
            canon(&nested),
            "host workspace member {} resolved the wrong workspace root; add it to the \
             `exclude` list in {ADMIN_WORKSPACE}",
            package.name
        );
    }
    Ok(())
}
