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

/// What a rinch package that isn't locked to a git commit of the rinch repo (a path
/// dependency, or a registry crate) is recorded under in [`locked_commits`].
pub const NOT_PINNED: &str = "not a git rev of the rinch repo";

/// The rinch commits a `Cargo.lock` locks, each with a package that uses it. A
/// package from the rinch repo is recognised by its source, whatever the URL's
/// spelling (https or ssh, with or without `.git` or a trailing `/`); a package
/// named `rinch` or `rinch-*` from anywhere else is recorded under [`NOT_PINNED`].
pub fn locked_commits(lock: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for package in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            package.lines().find_map(|l| {
                l.strip_prefix(key)
                    .and_then(|l| l.strip_prefix(" = \""))
                    .and_then(|l| l.strip_suffix('"'))
            })
        };
        let Some(name) = field("name") else { continue };
        let source = field("source");
        let commit = source
            .filter(|s| from_rinch_repo(s))
            .and_then(|s| s.rsplit_once('#').map(|(_, commit)| commit));
        let key = match commit {
            Some(commit) => commit,
            None if name == "rinch" || name.starts_with("rinch-") => NOT_PINNED,
            None => continue,
        };
        found
            .entry(key.to_string())
            .or_insert_with(|| name.to_string());
    }
    found
}

/// Whether a lockfile `source` is a git checkout of the rinch repo.
fn from_rinch_repo(source: &str) -> bool {
    let Some(url) = source.strip_prefix("git+") else {
        return false;
    };
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    path.ends_with("github.com/joeleaver/rinch") || path.ends_with("github.com:joeleaver/rinch")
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
    if commits.len() <= 1 && !commits.contains_key(NOT_PINNED) {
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
        let other = "[[package]]\nname = \"taffy\"\nsource = \"git+https://github.com/joeleaver/rinch-taffy?rev=c#c\"\n";
        assert!(locked_commits(other).is_empty());
    }

    #[test]
    fn any_spelling_of_the_rinch_repo_is_rinch() {
        for url in [
            "git+https://github.com/joeleaver/rinch?rev=a#a",
            "git+https://github.com/joeleaver/rinch/?branch=main#a",
            "git+ssh://git@github.com/joeleaver/rinch.git#a",
            "git+ssh://git@github.com:joeleaver/rinch.git?rev=a#a",
        ] {
            let lock = format!("[[package]]\nname = \"rinch-core\"\nsource = \"{url}\"\n");
            let found = locked_commits(&lock);
            assert_eq!(found.keys().collect::<Vec<_>>(), ["a"], "{url}");
        }
    }

    #[test]
    fn a_rinch_crate_not_from_a_git_rev_fails() {
        // A path dependency has no `source` at all.
        let path = "[[package]]\nname = \"rinch-editor-core\"\nversion = \"0.1.0\"\n";
        let mut locks = BTreeMap::new();
        locks.insert("Cargo.lock".into(), locked_commits(path));
        let problems = disagreements(&locks);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(NOT_PINNED), "{problems:?}");
    }
}
