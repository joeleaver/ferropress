//! `wasm-bindgen-version-lint` — one `wasm-bindgen` version, everywhere.
//!
//! The `wasm-bindgen` CLI must match the crate's `wasm-bindgen` version exactly, and
//! Ferropress has several separate lockfiles (the host workspace, the excluded
//! `ferropress-islands` / `ferropress-admin` / `ferropress-editor-bridge` crates). If
//! they drift apart a consumer building both wasm bundles needs two CLI installs. This
//! lint fails unless every tracked `Cargo.lock` that locks `wasm-bindgen` agrees on one
//! version, and every CLI pin in the CI workflow (`wasm-bindgen@<version>`) is that
//! same version.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// The CI workflow whose `wasm-bindgen@<version>` install pins are checked.
const CI_WORKFLOW: &str = ".github/workflows/ci.yml";

/// The locked `wasm-bindgen` version in a `Cargo.lock`, if it locks one. (Only the
/// crate itself is matched, not `wasm-bindgen-futures` / `-macro` / `-shared`.)
pub fn locked_version(lock: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line == "name = \"wasm-bindgen\"" {
            let version = lines.next()?.strip_prefix("version = \"")?;
            return Some(version.strip_suffix('"')?.to_string());
        }
    }
    None
}

/// Every `wasm-bindgen@<version>` pin in a workflow file, with its 1-based line.
pub fn cli_pins(workflow: &str) -> Vec<(usize, String)> {
    let mut pins = Vec::new();
    for (i, line) in workflow.lines().enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find("wasm-bindgen@") {
            let after = &rest[at + "wasm-bindgen@".len()..];
            let end = after
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(after.len());
            pins.push((i + 1, after[..end].to_string()));
            rest = &after[end..];
        }
    }
    pins
}

/// Problems with a set of (source, version) pairs: empty when they all agree and at
/// least one lockfile and one CLI pin exist (so the lint can't pass vacuously).
pub fn disagreements(locks: &BTreeMap<String, String>, pins: &[(usize, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    if locks.is_empty() {
        problems.push("no tracked Cargo.lock locks wasm-bindgen".to_string());
    }
    if pins.is_empty() {
        problems.push(format!(
            "{CI_WORKFLOW} has no `wasm-bindgen@<version>` CLI pin"
        ));
    }
    let mut all: Vec<(String, &str)> = locks
        .iter()
        .map(|(f, v)| (format!("{f} (locked)"), v.as_str()))
        .collect();
    all.extend(
        pins.iter()
            .map(|(line, v)| (format!("{CI_WORKFLOW}:{line} (CLI pin)"), v.as_str())),
    );
    if let Some((_, first)) = all.first().cloned() {
        for (src, v) in &all {
            if *v != first {
                problems.push(format!("{src} is {v}, expected {first}"));
            }
        }
    }
    problems
}

pub fn run(root: &Path) -> Result<()> {
    let output = Command::new("git")
        .args(["ls-files", "*Cargo.lock"])
        .current_dir(root)
        .output()
        .context("failed to run `git ls-files`")?;
    if !output.status.success() {
        bail!(
            "`git ls-files` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let mut locks = BTreeMap::new();
    for rel in String::from_utf8_lossy(&output.stdout).lines() {
        let text = std::fs::read_to_string(root.join(rel))
            .with_context(|| format!("failed to read {rel}"))?;
        if let Some(v) = locked_version(&text) {
            locks.insert(rel.to_string(), v);
        }
    }
    let workflow = std::fs::read_to_string(root.join(CI_WORKFLOW))
        .with_context(|| format!("failed to read {CI_WORKFLOW}"))?;
    let pins = cli_pins(&workflow);

    let problems = disagreements(&locks, &pins);
    if problems.is_empty() {
        println!(
            "wasm-bindgen-version lint: OK ({} lockfile(s) and {} CLI pin(s) all agree)",
            locks.len(),
            pins.len()
        );
        Ok(())
    } else {
        for p in &problems {
            eprintln!("  ✗ {p}");
        }
        bail!(
            "wasm-bindgen-version lint failed: the locked wasm-bindgen versions and the CLI \
             pin(s) must all be one version (bump them together)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.126\"\n\n\
        [[package]]\nname = \"wasm-bindgen-futures\"\nversion = \"0.4.76\"\n";

    #[test]
    fn reads_only_the_wasm_bindgen_crate_itself() {
        assert_eq!(locked_version(LOCK).as_deref(), Some("0.2.126"));
        let futures_only = "[[package]]\nname = \"wasm-bindgen-futures\"\nversion = \"0.4.76\"\n";
        assert_eq!(locked_version(futures_only), None);
    }

    #[test]
    fn finds_cli_pins_and_skips_comments() {
        let wf = "  # install wasm-bindgen@0.2.1 by hand\n    tool: wasm-bindgen@0.2.126\n";
        assert_eq!(cli_pins(wf), vec![(2, "0.2.126".to_string())]);
    }

    fn locks(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(f, v)| (f.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn agreement_passes_and_each_kind_of_drift_fails() {
        let pin = [(10, "0.2.126".to_string())];
        assert!(disagreements(&locks(&[("a", "0.2.126"), ("b", "0.2.126")]), &pin).is_empty());
        // Lockfile drift.
        let p = disagreements(&locks(&[("a", "0.2.126"), ("b", "0.2.125")]), &pin);
        assert_eq!(p.len(), 1);
        assert!(p[0].starts_with("b "));
        // CLI pin drift.
        let p = disagreements(&locks(&[("a", "0.2.126")]), &[(10, "0.2.125".to_string())]);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("ci.yml:10"));
        // Never passes vacuously.
        assert!(!disagreements(&locks(&[]), &pin).is_empty());
        assert!(!disagreements(&locks(&[("a", "0.2.126")]), &[]).is_empty());
    }
}
