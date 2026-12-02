//! `rhypedb-server` — install the rhypedb server binary at exactly the rev the
//! workspace pins, for the remote-store conformance suite (locally and in CI).
//!
//! The rev and repository are read from the root `Cargo.toml`'s
//! `[workspace.dependencies]`, never restated, so the server under test can
//! never drift from the client the adapter is built against. The binary lands
//! in `target/rhypedb-server/bin/rhypedb-server`, which is where
//! `ferropress-store-conformance` looks for it (overridable with
//! `FERROPRESS_RHYPEDB_SERVER_BIN`).
//!
//! It is built with the server's default features (`onnx-download`: the ONNX
//! runtime is fetched at build time), so it embeds, and the conformance suite
//! tests remote vector search for real. The embedding model itself is fetched
//! on first use into `FASTEMBED_CACHE_PATH` (the suite points it at
//! `target/fastembed-cache`, which CI caches).

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::repo_root;

/// The rhypedb crates that must all share one pinned source.
const PINNED_CRATES: &[&str] = &[
    "rhypedb-schema",
    "rhypedb-engine",
    "rhypedb-subscribe",
    "rhypedb-client",
    "rhypedb-wire",
];

/// Where the binary is installed, relative to the repo root (`--root`).
pub const INSTALL_ROOT: &str = "target/rhypedb-server";

/// The pinned rhypedb source: its git URL and exact rev.
#[derive(Debug, PartialEq, Eq)]
pub struct Pin {
    pub git: String,
    pub rev: String,
}

/// Read the single pinned rhypedb source from a workspace manifest, failing if
/// the rhypedb crates disagree or any is not a git+rev dependency.
pub fn read_pin(manifest: &str) -> Result<Pin> {
    let doc: toml::Table = toml::from_str(manifest).context("workspace Cargo.toml is not TOML")?;
    let deps = doc
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.as_table())
        .context("workspace Cargo.toml has no [workspace.dependencies]")?;
    let mut pin: Option<Pin> = None;
    for name in PINNED_CRATES {
        let dep = deps
            .get(*name)
            .and_then(|d| d.as_table())
            .with_context(|| format!("[workspace.dependencies] has no table entry for `{name}`"))?;
        let field = |key: &str| {
            dep.get(key)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .with_context(|| format!("`{name}` has no `{key}` (rhypedb must be git + rev)"))
        };
        let this = Pin {
            git: field("git")?,
            rev: field("rev")?,
        };
        match &pin {
            None => pin = Some(this),
            Some(p) if *p == this => {}
            Some(p) => bail!(
                "rhypedb crates disagree on their source: `{name}` is {}@{} but the others are {}@{}",
                this.git,
                this.rev,
                p.git,
                p.rev
            ),
        }
    }
    pin.context("no rhypedb crates listed")
}

/// `cargo install` the server at the pinned rev into [`INSTALL_ROOT`].
/// `cargo install` is a no-op when that exact source is already installed.
pub fn install() -> Result<()> {
    let root = repo_root()?;
    let manifest = std::fs::read_to_string(root.join("Cargo.toml"))
        .context("reading the workspace Cargo.toml")?;
    let pin = read_pin(&manifest)?;
    let install_root = root.join(INSTALL_ROOT);
    println!(
        "installing rhypedb-server {}@{} (with its ONNX embedder) into {}",
        pin.git,
        pin.rev,
        install_root.display()
    );
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = Command::new(cargo)
        .args(["install", "--locked", "--git"])
        .arg(&pin.git)
        .arg("--rev")
        .arg(&pin.rev)
        .arg("--root")
        .arg(&install_root)
        .args(["--bin", "rhypedb-server", "rhypedb-server"])
        .status()
        .context("failed to run `cargo install`")?;
    if !status.success() {
        bail!("`cargo install rhypedb-server` failed ({status})");
    }
    let bin = install_root.join("bin").join("rhypedb-server");
    if !Path::new(&bin).is_file() {
        bail!("cargo install succeeded but {} is missing", bin.display());
    }
    println!("rhypedb-server: {}", bin.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(client_rev: &str) -> String {
        let mut s = String::from("[workspace.dependencies]\n");
        for name in PINNED_CRATES {
            let rev = if *name == "rhypedb-client" {
                client_rev
            } else {
                "abc"
            };
            s.push_str(&format!(
                "{name} = {{ git = \"https://example.invalid/rhypedb.git\", rev = \"{rev}\" }}\n"
            ));
        }
        s
    }

    #[test]
    fn reads_the_shared_pin() {
        let pin = read_pin(&manifest("abc")).expect("pin");
        assert_eq!(pin.git, "https://example.invalid/rhypedb.git");
        assert_eq!(pin.rev, "abc");
    }

    #[test]
    fn refuses_disagreeing_revs() {
        let err = read_pin(&manifest("def")).expect_err("must refuse");
        assert!(err.to_string().contains("disagree"), "{err}");
    }

    #[test]
    fn refuses_a_non_git_dependency() {
        let m = manifest("abc").replace(
            "rhypedb-wire = { git = \"https://example.invalid/rhypedb.git\", rev = \"abc\" }",
            "rhypedb-wire = { path = \"../rhypedb/crates/rhypedb-wire\" }",
        );
        let err = read_pin(&m).expect_err("must refuse");
        assert!(err.to_string().contains("rhypedb-wire"), "{err}");
    }

    #[test]
    fn the_real_workspace_has_one_pin() {
        let root = repo_root().expect("root");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("read");
        read_pin(&manifest).expect("the workspace pins every rhypedb crate to one source");
    }
}
