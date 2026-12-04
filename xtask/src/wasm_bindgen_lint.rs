//! `wasm-bindgen-version-lint` — one `wasm-bindgen` version, everywhere.
//!
//! The `wasm-bindgen` CLI must match the crate's `wasm-bindgen` version exactly, and
//! Ferropress has several separate lockfiles (the host workspace, the excluded
//! `ferropress-islands` / `ferropress-admin` / `ferropress-editor-bridge` crates). If
//! they drift apart a consumer building both wasm bundles needs two CLI installs. This
//! lint fails unless every tracked `Cargo.lock` that locks `wasm-bindgen` agrees on one
//! version (and holds only one), and every CLI pin in every tracked GitHub workflow is
//! that same version.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// A CLI pin: (workflow file, 1-based line, version).
pub type Pin = (String, usize, String);

/// The locked `wasm-bindgen` versions in a `Cargo.lock`: every entry, so two versions
/// in one lock (itself drift) are visible. Only the crate itself is matched, not
/// `wasm-bindgen-futures` / `-macro` / `-shared`.
pub fn locked_versions(lock: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line == "name = \"wasm-bindgen\""
            && let Some(v) = lines
                .next()
                .and_then(|l| l.strip_prefix("version = \""))
                .and_then(|l| l.strip_suffix('"'))
        {
            found.push(v.to_string());
        }
    }
    found
}

/// The leading `0.2.126`-style version token of `s`.
fn version_token(s: &str) -> &str {
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    &s[..end]
}

/// Every wasm-bindgen CLI version pin in a workflow file, with its 1-based line:
/// `wasm-bindgen@X`, `wasm-bindgen-cli@X`, and a `--version X` / `--version=X` on a line
/// that names `wasm-bindgen-cli` (e.g. `cargo install`). Comment lines are skipped.
pub fn cli_pins(workflow: &str) -> Vec<(usize, String)> {
    let mut pins = Vec::new();
    for (i, line) in workflow.lines().enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        for marker in ["wasm-bindgen@", "wasm-bindgen-cli@"] {
            let mut rest = line;
            while let Some(at) = rest.find(marker) {
                let after = &rest[at + marker.len()..];
                let v = version_token(after);
                pins.push((i + 1, v.to_string()));
                rest = &after[v.len()..];
            }
        }
        if line.contains("wasm-bindgen-cli") {
            let mut rest = line;
            while let Some(at) = rest.find("--version") {
                let after = &rest[at + "--version".len()..];
                let after = after.trim_start_matches([' ', '=']);
                let v = version_token(after);
                pins.push((i + 1, v.to_string()));
                rest = after;
            }
        }
    }
    pins
}

/// Problems with a set of lockfile and CLI-pin versions: empty when they all agree and
/// at least one lockfile and one CLI pin exist (so the lint can't pass vacuously).
pub fn disagreements(locks: &BTreeMap<String, Vec<String>>, pins: &[Pin]) -> Vec<String> {
    let mut problems = Vec::new();
    if locks.is_empty() {
        problems.push("no tracked Cargo.lock locks wasm-bindgen".to_string());
    }
    if pins.is_empty() {
        problems.push("no workflow has a wasm-bindgen CLI version pin".to_string());
    }
    let mut all: Vec<(String, &str)> = Vec::new();
    for (f, vs) in locks {
        for v in vs {
            all.push((format!("{f} (locked)"), v.as_str()));
        }
    }
    for (f, line, v) in pins {
        all.push((format!("{f}:{line} (CLI pin)"), v.as_str()));
    }
    if let Some((_, first)) = all.first().cloned() {
        for (src, v) in &all {
            if *v != first {
                problems.push(format!("{src} is {v:?}, expected {first:?}"));
            }
        }
    }
    problems
}

pub(crate) fn git_ls_files(root: &Path, patterns: &[&str]) -> Result<Vec<String>> {
    let output = Command::new("git")
        .arg("ls-files")
        .args(patterns)
        .current_dir(root)
        .output()
        .context("failed to run `git ls-files`")?;
    if !output.status.success() {
        bail!(
            "`git ls-files` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

pub fn run(root: &Path) -> Result<()> {
    let mut locks = BTreeMap::new();
    for rel in git_ls_files(root, &["*Cargo.lock"])? {
        let text = std::fs::read_to_string(root.join(&rel))
            .with_context(|| format!("failed to read {rel}"))?;
        let versions = locked_versions(&text);
        if !versions.is_empty() {
            locks.insert(rel, versions);
        }
    }
    let workflows = git_ls_files(
        root,
        &[".github/workflows/*.yml", ".github/workflows/*.yaml"],
    )?;
    let mut pins: Vec<Pin> = Vec::new();
    for rel in &workflows {
        let text = std::fs::read_to_string(root.join(rel))
            .with_context(|| format!("failed to read {rel}"))?;
        for (line, v) in cli_pins(&text) {
            pins.push((rel.clone(), line, v));
        }
    }

    let problems = disagreements(&locks, &pins);
    if problems.is_empty() {
        println!(
            "wasm-bindgen-version lint: OK ({} lockfile(s) and {} CLI pin(s) in {} workflow(s) \
             all agree)",
            locks.len(),
            pins.len(),
            workflows.len()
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

    fn pin(file: &str, line: usize, v: &str) -> Pin {
        (file.to_string(), line, v.to_string())
    }

    fn locks(pairs: &[(&str, &str)]) -> BTreeMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(f, v)| (f.to_string(), vec![v.to_string()]))
            .collect()
    }

    #[test]
    fn reads_only_the_wasm_bindgen_crate_itself() {
        assert_eq!(locked_versions(LOCK), vec!["0.2.126"]);
        let futures_only = "[[package]]\nname = \"wasm-bindgen-futures\"\nversion = \"0.4.76\"\n";
        assert!(locked_versions(futures_only).is_empty());
    }

    #[test]
    fn two_versions_in_one_lock_is_drift() {
        let two = "[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.125\"\n\n\
            [[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.126\"\n";
        assert_eq!(locked_versions(two), vec!["0.2.125", "0.2.126"]);
        let locks: BTreeMap<_, _> = [("a".to_string(), locked_versions(two))].into();
        let d = disagreements(&locks, &[pin("ci.yml", 1, "0.2.125")]);
        assert_eq!(d.len(), 1);
        assert!(d[0].starts_with("a "));
    }

    #[test]
    fn finds_cli_pins_and_skips_comments() {
        let wf = "  # install wasm-bindgen@0.2.1 by hand\n    tool: wasm-bindgen@0.2.126\n";
        assert_eq!(cli_pins(wf), vec![(2, "0.2.126".to_string())]);
    }

    #[test]
    fn matches_every_pin_syntax() {
        let wf = "tool: wasm-bindgen-cli@0.2.1\n\
                  run: cargo install wasm-bindgen-cli --version 0.2.2\n\
                  run: cargo install --version=0.2.3 wasm-bindgen-cli\n\
                  run: cargo install wasm-bindgen-cli --locked --version=0.2.4 --force\n\
                  run: cargo install cargo-nextest --version 0.9.1\n";
        let got: Vec<_> = cli_pins(wf).into_iter().collect();
        assert_eq!(
            got,
            vec![
                (1, "0.2.1".to_string()),
                (2, "0.2.2".to_string()),
                (3, "0.2.3".to_string()),
                (4, "0.2.4".to_string()),
            ]
        );
    }

    #[test]
    fn agreement_passes_and_each_kind_of_drift_fails() {
        let p = [pin("ci.yml", 10, "0.2.126")];
        assert!(disagreements(&locks(&[("a", "0.2.126"), ("b", "0.2.126")]), &p).is_empty());
        // Lockfile drift.
        let d = disagreements(&locks(&[("a", "0.2.126"), ("b", "0.2.125")]), &p);
        assert_eq!(d.len(), 1);
        assert!(d[0].starts_with("b "));
        // CLI pin drift.
        let d = disagreements(&locks(&[("a", "0.2.126")]), &[pin("ci.yml", 10, "0.2.125")]);
        assert_eq!(d.len(), 1);
        assert!(d[0].contains("ci.yml:10"));
        // Never passes vacuously.
        assert!(!disagreements(&locks(&[]), &p).is_empty());
        assert!(!disagreements(&locks(&[("a", "0.2.126")]), &[]).is_empty());
    }

    #[test]
    fn a_pin_in_any_workflow_file_is_checked() {
        let pins = [
            pin(".github/workflows/ci.yml", 3, "0.2.126"),
            pin(".github/workflows/release.yaml", 7, "0.2.125"),
        ];
        let d = disagreements(&locks(&[("a", "0.2.126")]), &pins);
        assert_eq!(d.len(), 1);
        assert!(d[0].contains("release.yaml:7"));
    }
}
