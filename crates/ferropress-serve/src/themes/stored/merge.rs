//! The file-level three-way rebase (`docs/design/theme-editing.md`, section 3.4, step 2):
//! rebase a tree ("ours") from the base it was made on onto another base ("theirs"), path
//! by path over all three trees, each path a blob hash or absent:
//!
//! - ours = base → take theirs (we didn't touch it; follow the files, adds and deletes too);
//! - theirs = base → keep ours (the files didn't change it; keep the edit);
//! - ours = theirs → keep it (both made the same change: how an exported change comes home);
//! - otherwise → a **conflict**.
//!
//! Pure: it compares hashes and reads no bytes. The deploy rebase at boot, the draft's
//! rebase (`rebase_theme`) and an `edits_only` revert (section 11.4) all use it.

use std::collections::BTreeSet;

use serde_json::{Value as Json, json};

use super::tree::{Tree, TreeEntry};

/// What raised a conflict, which decides how it stands against a later rebase of the draft
/// holding it (`super::draft_rebase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConflictSource {
    /// A rebase: ours against an upstream tree (a deploy's files, or the live revision).
    #[default]
    Rebase,
    /// An `edits_only` revert (section 11.4): the reverted revision's edit (ours) against
    /// the newest files (theirs). The tree the draft sits on, the live revision it started
    /// from, plays no part in it.
    Revert,
}

/// One path both sides changed differently: its version on the base, on our side and on
/// theirs (`None` where the path is absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileConflict {
    pub path: String,
    pub base: Option<TreeEntry>,
    pub ours: Option<TreeEntry>,
    pub theirs: Option<TreeEntry>,
    pub source: ConflictSource,
}

impl FileConflict {
    /// The record's JSON (a draft's `conflicts` entry): the path and each side's SHA-256,
    /// `null` where absent, and `"source": "revert"` for a revert's conflict (absent for a
    /// rebase's, as records written before the field have it).
    pub fn to_json(&self) -> Json {
        let side = |e: &Option<TreeEntry>| match e {
            Some(e) => json!({ "sha256": e.sha256, "size": e.size }),
            None => Json::Null,
        };
        let mut record = json!({
            "path": self.path,
            "base": side(&self.base),
            "ours": side(&self.ours),
            "theirs": side(&self.theirs),
        });
        if self.source == ConflictSource::Revert {
            record["source"] = json!("revert");
        }
        record
    }

    /// Read a draft's `conflicts` entry back.
    pub fn from_json(value: &Json) -> Option<Self> {
        let side = |key: &str| -> Option<Option<TreeEntry>> {
            match value.get(key)? {
                Json::Null => Some(None),
                e => Some(Some(TreeEntry {
                    sha256: e.get("sha256")?.as_str()?.to_owned(),
                    size: e.get("size")?.as_u64()?,
                })),
            }
        };
        let source = match value.get("source") {
            None => ConflictSource::Rebase,
            Some(Json::String(s)) if s == "revert" => ConflictSource::Revert,
            Some(_) => return None,
        };
        Some(Self {
            path: value.get("path")?.as_str()?.to_owned(),
            base: side("base")?,
            ours: side("ours")?,
            theirs: side("theirs")?,
            source,
        })
    }
}

/// A draft's `conflicts` field for `conflicts`: `None` when there are none.
pub(super) fn conflicts_to_json(conflicts: &[FileConflict]) -> Option<Json> {
    (!conflicts.is_empty())
        .then(|| Json::Array(conflicts.iter().map(FileConflict::to_json).collect()))
}

/// The conflicts a draft's `conflicts` field holds.
pub(super) fn conflicts_from_json(value: Option<&Json>) -> super::error::Result<Vec<FileConflict>> {
    match value {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Array(items)) => items
            .iter()
            .map(|item| {
                FileConflict::from_json(item).ok_or_else(|| {
                    super::error::StoredThemeError::corrupt(format!(
                        "malformed draft conflict entry: {item}"
                    ))
                })
            })
            .collect(),
        Some(other) => Err(super::error::StoredThemeError::corrupt(format!(
            "a draft's conflicts are not a list: {other}"
        ))),
    }
}

impl super::records::Draft {
    /// The conflicts the draft still holds, in path order: what a person resolves before
    /// publishing.
    pub fn open_conflicts(&self) -> super::error::Result<Vec<FileConflict>> {
        conflicts_from_json(self.conflicts.as_ref())
    }
}

/// The result of a rebase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    /// The merged tree. A conflicted path holds our version (or stays absent), so the tree
    /// is always complete; resolving it replaces that version.
    pub tree: Tree,
    /// The paths both sides changed differently, in path order.
    pub conflicts: Vec<FileConflict>,
    /// The paths whose version the merge took from theirs where it differs from ours (the
    /// files' changes that reach our tree), in path order. Section 3.4's "older version"
    /// check looks only at these.
    pub taken: Vec<String>,
}

impl Merge {
    /// Whether the merge has no conflict.
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// Rebase `ours` from `base` onto `theirs` (module docs).
pub fn three_way(base: &Tree, ours: &Tree, theirs: &Tree) -> Merge {
    let paths: BTreeSet<&str> = base
        .iter()
        .chain(ours.iter())
        .chain(theirs.iter())
        .map(|(p, _)| p)
        .collect();
    let mut merge = Merge {
        tree: Tree::new(),
        conflicts: Vec::new(),
        taken: Vec::new(),
    };
    for path in paths {
        let (b, o, t) = (base.get(path), ours.get(path), theirs.get(path));
        let pick = if same(o, b) {
            if !same(t, o) {
                merge.taken.push(path.to_owned());
            }
            t
        } else if same(t, b) || same(o, t) {
            o
        } else {
            merge.conflicts.push(FileConflict {
                path: path.to_owned(),
                base: b.cloned(),
                ours: o.cloned(),
                theirs: t.cloned(),
                source: ConflictSource::Rebase,
            });
            o
        };
        if let Some(entry) = pick {
            merge.tree.insert(path.to_owned(), entry.clone());
        }
    }
    merge
}

/// Whether two versions of a path are the same file (or both absent). The hash names the
/// bytes; the size follows from them.
pub(super) fn same(a: Option<&TreeEntry>, b: Option<&TreeEntry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.sha256 == b.sha256,
        _ => false,
    }
}

/// Section 3.4, step 3's "brought back" check: the paths of `merge.taken` whose version in
/// `theirs` (or absence) is one an `earlier` base had, and that `from` (the base the rebase
/// started from) had moved past. `earlier` is every base that became newest before `from`
/// did. In path order.
pub fn older_versions(merge: &Merge, from: &Tree, theirs: &Tree, earlier: &[&Tree]) -> Vec<String> {
    merge
        .taken
        .iter()
        .filter(|path| {
            let now = theirs.get(path);
            !same(from.get(path), now) && earlier.iter().any(|base| same(base.get(path), now))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> Tree {
        let mut t = Tree::new();
        for (path, body) in files {
            t.insert((*path).to_owned(), TreeEntry::of(body.as_bytes()));
        }
        t
    }

    #[test]
    fn untouched_paths_follow_theirs_including_adds_and_deletes() {
        let base = tree(&[("a", "1"), ("gone", "x")]);
        let ours = base.clone();
        let theirs = tree(&[("a", "2"), ("new", "n")]);
        let m = three_way(&base, &ours, &theirs);
        assert_eq!(m.tree, theirs);
        assert!(m.is_clean());
        assert_eq!(m.taken, ["a", "gone", "new"]);
    }

    #[test]
    fn edits_the_files_did_not_touch_are_kept() {
        let base = tree(&[("a", "1"), ("b", "1")]);
        let ours = tree(&[("a", "edit"), ("b", "1"), ("mine", "m")]);
        let theirs = tree(&[("a", "1"), ("b", "2")]);
        let m = three_way(&base, &ours, &theirs);
        assert_eq!(m.tree, tree(&[("a", "edit"), ("b", "2"), ("mine", "m")]));
        assert!(m.is_clean());
        assert_eq!(m.taken, ["b"]);
    }

    #[test]
    fn the_same_change_on_both_sides_is_no_conflict() {
        let base = tree(&[("a", "1"), ("d", "x")]);
        let ours = tree(&[("a", "2")]);
        let theirs = tree(&[("a", "2")]);
        let m = three_way(&base, &ours, &theirs);
        assert_eq!(m.tree, theirs);
        assert!(m.is_clean());
        assert!(m.taken.is_empty());
    }

    #[test]
    fn different_changes_conflict_and_keep_ours_in_the_tree() {
        let base = tree(&[("a", "1"), ("b", "1"), ("c", "1")]);
        let ours = tree(&[("a", "ours"), ("c", "ours")]);
        let theirs = tree(&[("a", "theirs"), ("b", "theirs")]);
        let m = three_way(&base, &ours, &theirs);
        let paths: Vec<&str> = m.conflicts.iter().map(|c| c.path.as_str()).collect();
        // a: both modified; b: we deleted, they modified; c: we modified, they deleted.
        assert_eq!(paths, ["a", "b", "c"]);
        assert_eq!(m.tree, ours);
        assert_eq!(m.conflicts[1].ours, None);
        assert_eq!(m.conflicts[2].theirs, None);
        let back = FileConflict::from_json(&m.conflicts[1].to_json()).unwrap();
        assert_eq!(back, m.conflicts[1]);
        let revert = FileConflict {
            source: ConflictSource::Revert,
            ..m.conflicts[0].clone()
        };
        assert_eq!(FileConflict::from_json(&revert.to_json()).unwrap(), revert);
    }

    #[test]
    fn a_path_both_sides_added_differently_conflicts() {
        let base = tree(&[]);
        let m = three_way(&base, &tree(&[("n", "o")]), &tree(&[("n", "t")]));
        assert_eq!(m.conflicts.len(), 1);
        assert_eq!(m.conflicts[0].base, None);
    }

    #[test]
    fn a_version_an_earlier_base_had_is_older_and_a_new_one_is_not() {
        let b1 = tree(&[("a", "1"), ("b", "1"), ("old", "o")]);
        let b2 = tree(&[("a", "2"), ("b", "2")]);
        // b3 takes `a` back to b1's version, brings `old` back, and moves `b` forward.
        let b3 = tree(&[("a", "1"), ("b", "3"), ("old", "o")]);
        let m = three_way(&b2, &b2, &b3);
        assert_eq!(older_versions(&m, &b2, &b3, &[&b1]), ["a", "old"]);
        assert!(older_versions(&m, &b2, &b3, &[]).is_empty());
        // Going back to an earlier absence counts too.
        let b4 = tree(&[("a", "2")]);
        let m = three_way(&b2, &b2, &b4);
        let b0 = tree(&[("a", "2")]);
        assert_eq!(older_versions(&m, &b2, &b4, &[&b0]), ["b"]);
    }
}
