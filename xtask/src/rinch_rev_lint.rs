//! One rinch rev, everywhere.
//!
//! rinch is an upstream pinned by exact git rev. Its crates are chosen on merit by
//! any crate (only `ferropress-core` takes none), but they must all be the same rev:
//! the admin SPA hands the bridge's `DocNode` to its own `rinch-editor-core`, and two
//! revs would make two different types (or two different Markdown dialects) of what
//! is meant to be one. Ferropress has several lockfiles (the host workspace and the
//! excluded wasm crates), so this checks what they actually lock: every rinch
//! package in every tracked `Cargo.lock` must come from one commit.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::wasm_bindgen_lint::git_ls_files;

/// The rinch commits a `Cargo.lock` locks, each with a package that uses it.
pub fn locked_commits(lock: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut name = "";
    for line in lock.lines() {
        if let Some(n) = line
            .strip_prefix("name = \"")
            .and_then(|l| l.strip_suffix('"'))
        {
            name = n;
        } else if let Some(source) = line
            .strip_prefix("source = \"git+https://github.com/joeleaver/rinch")
            .filter(|rest| rest.starts_with(".git") || rest.starts_with('?'))
            .and_then(|l| l.strip_suffix('"'))
            && let Some((_, commit)) = source.rsplit_once('#')
        {
            found
                .entry(commit.to_string())
                .or_insert_with(|| name.to_string());
        }
    }
    found
}

/// Where the locks disagree: empty when every lock holds at most one rinch commit and
/// all of them are the same.
pub fn disagreements(locks: &BTreeMap<String, BTreeMap<String, String>>) -> Vec<String> {
    let mut commits: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (lock, found) in locks {
        for (commit, package) in found {
            commits
                .entry(commit)
                .or_default()
                .push(format!("{lock} ({package})"));
        }
    }
    if commits.len() <= 1 {
        return Vec::new();
    }
    commits
        .into_iter()
        .map(|(commit, wheres)| format!("rinch {commit} in {}", wheres.join(", ")))
        .collect()
}

pub fn run(root: &Path) -> Result<()> {
    let mut locks = BTreeMap::new();
    for rel in git_ls_files(root, &["*Cargo.lock"])? {
        let text = std::fs::read_to_string(root.join(&rel))
            .with_context(|| format!("failed to read {rel}"))?;
        let found = locked_commits(&text);
        if !found.is_empty() {
            locks.insert(rel, found);
        }
    }
    let problems = disagreements(&locks);
    if problems.is_empty() {
        println!(
            "rinch-rev lint: OK ({} lockfile(s) lock rinch at one rev)",
            locks.len()
        );
        Ok(())
    } else {
        for p in &problems {
            eprintln!("  ✗ {p}");
        }
        bail!("rinch-rev lint: the lockfiles lock more than one rinch rev; move them together")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "source = \"git+https://github.com/joeleaver/rinch.git?rev=";

    fn lock(entries: &[(&str, &str)]) -> String {
        entries
            .iter()
            .map(|(name, commit)| {
                format!("[[package]]\nname = \"{name}\"\nversion = \"0.1.0\"\n{SRC}{commit}#{commit}\"\n")
            })
            .collect()
    }

    #[test]
    fn one_rev_everywhere_passes() {
        let mut locks = BTreeMap::new();
        locks.insert(
            "Cargo.lock".into(),
            locked_commits(&lock(&[("rinch-editor-core", "aaa")])),
        );
        locks.insert(
            "crates/x/Cargo.lock".into(),
            locked_commits(&lock(&[("rinch-core", "aaa"), ("rinch", "aaa")])),
        );
        assert!(disagreements(&locks).is_empty());
    }

    #[test]
    fn two_revs_across_lockfiles_or_in_one_fail() {
        let mut locks = BTreeMap::new();
        locks.insert(
            "Cargo.lock".into(),
            locked_commits(&lock(&[("rinch-editor-core", "aaa")])),
        );
        locks.insert(
            "crates/x/Cargo.lock".into(),
            locked_commits(&lock(&[("rinch", "bbb")])),
        );
        let problems = disagreements(&locks);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems[1].contains("crates/x/Cargo.lock (rinch)"),
            "{problems:?}"
        );

        let mut one = BTreeMap::new();
        one.insert(
            "Cargo.lock".into(),
            locked_commits(&lock(&[("rinch-core", "aaa"), ("rinch-dom", "bbb")])),
        );
        assert_eq!(disagreements(&one).len(), 2);
    }

    #[test]
    fn other_git_sources_are_not_rinch() {
        let other =
            "name = \"taffy\"\nsource = \"git+https://github.com/joeleaver/taffy-fork?rev=c#c\"\n";
        assert!(locked_commits(other).is_empty());
    }
}
