//! The file-level three-way rebase (`docs/design/theme-editing.md`, section 3.4, step 2):
//! move a tree's own changes from one file base onto another, path by path.
//!
//! It is pure: trees in, a tree and its conflicts out. The deploy rebase at boot, bringing
//! a draft up to date, and an `edits_only` revert (section 11.4) all use it. Telling which
//! files the result takes back to an older version (section 3.4, step 3) needs the order in
//! which bases became newest, so it is layered on top by the callers that have it.

use std::collections::BTreeSet;

use serde_json::{Value as Json, json};

use super::error::{Result, StoredThemeError};
use super::tree::{Tree, TreeEntry};

/// A path both sides changed differently from the base: the person resolves it (keep ours,
/// take theirs, or edit). Each side is the file's entry there, or `None` where it is absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    pub path: String,
    pub base: Option<TreeEntry>,
    pub ours: Option<TreeEntry>,
    pub theirs: Option<TreeEntry>,
}

/// A rebased tree and the paths it could not merge. A conflicted path holds **ours** in
/// the tree (absent if ours deleted it), so the tree is always a complete theme that keeps
/// what the person had until they resolve it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rebased {
    pub tree: Tree,
    pub conflicts: Vec<MergeConflict>,
}

/// Rebase `ours` (a tree that sat on `base`) onto `theirs` (the new base), path by path
/// over all three trees, comparing contents by hash:
///
/// - ours = base → take theirs (the edit didn't touch it; follow the files, adds and
///   deletes included);
/// - theirs = base → keep ours (the files didn't change it; keep the edit);
/// - ours = theirs → keep it (both made the same change);
/// - otherwise → a conflict.
pub fn rebase_tree(base: &Tree, ours: &Tree, theirs: &Tree) -> Rebased {
    let paths: BTreeSet<&str> = base
        .iter()
        .chain(ours.iter())
        .chain(theirs.iter())
        .map(|(p, _)| p)
        .collect();
    let mut tree = Tree::new();
    let mut conflicts = Vec::new();
    for path in paths {
        let (b, o, t) = (
            sha(base.get(path)),
            sha(ours.get(path)),
            sha(theirs.get(path)),
        );
        let take = if o == b {
            theirs.get(path)
        } else if t == b || o == t {
            ours.get(path)
        } else {
            conflicts.push(MergeConflict {
                path: path.to_owned(),
                base: base.get(path).cloned(),
                ours: ours.get(path).cloned(),
                theirs: theirs.get(path).cloned(),
            });
            ours.get(path)
        };
        if let Some(entry) = take {
            tree.insert(path.to_owned(), entry.clone());
        }
    }
    Rebased { tree, conflicts }
}

fn sha(entry: Option<&TreeEntry>) -> Option<&str> {
    entry.map(|e| e.sha256.as_str())
}

impl MergeConflict {
    /// The draft record's form (`ThemeDraft.conflicts` is a list of these):
    /// `{ "path", "base", "ours", "theirs" }`, each side `{ "sha256", "size" }` or `null`.
    pub fn to_json(&self) -> Json {
        let side = |e: &Option<TreeEntry>| match e {
            Some(e) => json!({ "sha256": e.sha256, "size": e.size }),
            None => Json::Null,
        };
        json!({
            "path": self.path,
            "base": side(&self.base),
            "ours": side(&self.ours),
            "theirs": side(&self.theirs),
        })
    }

    /// Read one of [`to_json`](Self::to_json)'s objects, refusing a malformed one.
    pub fn from_json(value: &Json) -> Result<Self> {
        let bad =
            |why: &str| StoredThemeError::corrupt(format!("malformed stored conflict: {why}"));
        let path = value
            .get("path")
            .and_then(Json::as_str)
            .ok_or_else(|| bad("no path"))?;
        let side = |key: &str| -> Result<Option<TreeEntry>> {
            match value.get(key) {
                None | Some(Json::Null) => Ok(None),
                Some(entry) => {
                    let one = Tree::from_json(&json!({ path: entry }))?;
                    Ok(one.get(path).cloned())
                }
            }
        };
        Ok(Self {
            path: path.to_owned(),
            base: side("base")?,
            ours: side("ours")?,
            theirs: side("theirs")?,
        })
    }

    /// A conflict list as the draft stores it: `None` (the field's null) for no conflicts.
    pub fn list_to_json(conflicts: &[MergeConflict]) -> Option<Json> {
        (!conflicts.is_empty()).then(|| Json::Array(conflicts.iter().map(Self::to_json).collect()))
    }

    /// Read a draft's stored conflict list.
    pub fn list_from_json(value: Option<&Json>) -> Result<Vec<MergeConflict>> {
        match value {
            None | Some(Json::Null) => Ok(Vec::new()),
            Some(Json::Array(items)) => items.iter().map(Self::from_json).collect(),
            Some(_) => Err(StoredThemeError::corrupt(
                "malformed stored conflicts: not a list",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> Tree {
        let mut t = Tree::new();
        for (p, body) in files {
            t.insert((*p).to_owned(), TreeEntry::of(body.as_bytes()));
        }
        t
    }

    /// Every row of the section 3.4 rule, adds and deletes included.
    #[test]
    fn the_file_level_rule_case_by_case() {
        let base = tree(&[
            ("untouched", "b"),
            ("edited", "b"),
            ("deployed", "b"),
            ("both-same", "b"),
            ("both-differ", "b"),
            ("deleted-by-us", "b"),
            ("deleted-by-them", "b"),
            ("we-delete-they-edit", "b"),
        ]);
        let ours = tree(&[
            ("untouched", "b"),
            ("edited", "ours"),
            ("deployed", "b"),
            ("both-same", "same"),
            ("both-differ", "ours"),
            ("deleted-by-them", "b"),
            ("added-by-us", "new"),
        ]);
        let theirs = tree(&[
            ("untouched", "b"),
            ("edited", "b"),
            ("deployed", "theirs"),
            ("both-same", "same"),
            ("both-differ", "theirs"),
            ("deleted-by-us", "b"),
            ("we-delete-they-edit", "theirs"),
            ("added-by-them", "new2"),
        ]);
        let got = rebase_tree(&base, &ours, &theirs);
        let want = tree(&[
            ("untouched", "b"),
            ("edited", "ours"),
            ("deployed", "theirs"),
            ("both-same", "same"),
            ("both-differ", "ours"),
            ("added-by-us", "new"),
            ("added-by-them", "new2"),
        ]);
        assert_eq!(got.tree, want);
        let conflicted: Vec<&str> = got.conflicts.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(conflicted, ["both-differ", "we-delete-they-edit"]);
        let gone = &got.conflicts[1];
        assert_eq!(gone.ours, None);
        assert_eq!(gone.theirs, Some(TreeEntry::of(b"theirs")));
    }

    #[test]
    fn both_adding_different_files_at_one_path_conflicts() {
        let got = rebase_tree(&Tree::new(), &tree(&[("x", "a")]), &tree(&[("x", "b")]));
        assert_eq!(got.conflicts.len(), 1);
        assert_eq!(got.conflicts[0].base, None);
        assert_eq!(got.tree, tree(&[("x", "a")]), "a conflict keeps ours");
    }

    #[test]
    fn rebasing_onto_the_same_base_changes_nothing() {
        let base = tree(&[("a", "1"), ("b", "2")]);
        let ours = tree(&[("a", "9"), ("c", "3")]);
        let got = rebase_tree(&base, &ours, &base);
        assert_eq!(got.tree, ours);
        assert!(got.conflicts.is_empty());
    }

    #[test]
    fn conflicts_round_trip_through_the_record() {
        let got = rebase_tree(
            &tree(&[("x", "b")]),
            &tree(&[("x", "o")]),
            &tree(&[("y", "t")]),
        );
        let stored = MergeConflict::list_to_json(&got.conflicts).unwrap();
        let back = MergeConflict::list_from_json(Some(&stored)).unwrap();
        assert_eq!(back, got.conflicts);
        assert_eq!(MergeConflict::list_to_json(&[]), None);
        assert!(MergeConflict::list_from_json(Some(&json!({}))).is_err());
    }
}
