//! Conflict resolutions as records (`docs/design/theme-editing.md`, sections 3.4 and 3.5).
//!
//! When a person resolves a conflicted file (keep ours, or take theirs), the draft records
//! the choice: the path, which side, the base the draft was being rebased onto, and the
//! version chosen (a blob hash, or absence). Publishing the draft copies the choices into
//! the revision, and every later revision carries forward the ones still **in force**: the
//! choices whose path still holds the version chosen. A later change to that file (an edit,
//! a deploy that moves it on) ends the choice.
//!
//! The deploy rebase reads them. A file a person chose is a file a person decided, so when a
//! later deploy takes it back to an older version, the rebase waits for a person ("older
//! version", step 3) even if the theme's live tree is otherwise exactly its files. Without
//! the record, "take theirs" made the theme look unedited, and an unedited theme follows its
//! files with no hold.

use std::collections::BTreeMap;

use serde_json::{Value as Json, json};

use super::error::{Result, StoredThemeError};
use super::merge::FileConflict;
use super::tree::{Tree, TreeEntry};

/// How to resolve one conflicted file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Keep our version (the live edit, or the draft's).
    KeepOurs,
    /// Take the files' version.
    TakeTheirs,
}

impl Resolution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KeepOurs => "keep_ours",
            Self::TakeTheirs => "take_theirs",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "keep_ours" => Some(Self::KeepOurs),
            "take_theirs" => Some(Self::TakeTheirs),
            _ => None,
        }
    }
}

/// A person's resolution of one conflicted file, as the draft and the revisions record it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictResolution {
    pub path: String,
    pub choice: Resolution,
    /// The base the draft was rebased onto when the person chose (the one a publish of it
    /// sits on): a record of the moment of the choice, for history. It is not the base of
    /// the revision that carries the choice later, and nothing decides by it; whether a
    /// choice is in force depends only on [`sha256`](Self::sha256).
    pub base: String,
    /// The SHA-256 of the version chosen; `None` when the choice was the file's absence.
    pub sha256: Option<String>,
}

impl ConflictResolution {
    /// The resolution of `conflict` by `choice`, in a draft that publishes onto `base`.
    pub fn of(conflict: &FileConflict, choice: Resolution, base: &str) -> Self {
        let chosen = match choice {
            Resolution::KeepOurs => &conflict.ours,
            Resolution::TakeTheirs => &conflict.theirs,
        };
        Self {
            path: conflict.path.clone(),
            choice,
            base: base.to_owned(),
            sha256: chosen.as_ref().map(|e| e.sha256.clone()),
        }
    }

    /// Whether `tree` still holds the version chosen at the path.
    pub fn holds_in(&self, tree: &Tree) -> bool {
        tree.get(&self.path).map(|e: &TreeEntry| e.sha256.as_str()) == self.sha256.as_deref()
    }

    fn to_json(&self) -> Json {
        json!({
            "path": self.path,
            "choice": self.choice.as_str(),
            "base": self.base,
            "sha256": self.sha256,
        })
    }

    fn from_json(value: &Json) -> Option<Self> {
        Some(Self {
            path: value.get("path")?.as_str()?.to_owned(),
            choice: Resolution::parse(value.get("choice")?.as_str()?)?,
            base: value.get("base")?.as_str()?.to_owned(),
            sha256: match value.get("sha256")? {
                Json::Null => None,
                Json::String(s) => Some(s.clone()),
                _ => return None,
            },
        })
    }
}

/// A record's `resolutions` field: `None` (written as a field-level `Null`) when there are
/// none.
pub(super) fn resolutions_to_json(resolutions: &[ConflictResolution]) -> Option<Json> {
    (!resolutions.is_empty()).then(|| {
        Json::Array(
            resolutions
                .iter()
                .map(ConflictResolution::to_json)
                .collect(),
        )
    })
}

/// The resolutions a record's `resolutions` field holds (none when it is absent).
pub(super) fn resolutions_from_json(value: Option<&Json>) -> Result<Vec<ConflictResolution>> {
    match value {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Array(items)) => items
            .iter()
            .map(|item| {
                ConflictResolution::from_json(item).ok_or_else(|| {
                    StoredThemeError::corrupt(format!("malformed conflict resolution: {item}"))
                })
            })
            .collect(),
        Some(other) => Err(StoredThemeError::corrupt(format!(
            "conflict resolutions are not a list: {other}"
        ))),
    }
}

/// The resolutions in force in `tree`: of every source list, the ones whose path still holds
/// the version chosen, one per path, a later list winning over an earlier one for a path.
/// In path order.
pub(super) fn in_force(tree: &Tree, sources: &[&[ConflictResolution]]) -> Vec<ConflictResolution> {
    let mut by_path: BTreeMap<&str, &ConflictResolution> = BTreeMap::new();
    for list in sources {
        for r in list.iter().filter(|r| r.holds_in(tree)) {
            by_path.insert(&r.path, r);
        }
    }
    by_path.into_values().cloned().collect()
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

    fn chose(path: &str, body: Option<&str>, choice: Resolution) -> ConflictResolution {
        ConflictResolution {
            path: path.to_owned(),
            choice,
            base: "b".to_owned(),
            sha256: body.map(|b| TreeEntry::of(b.as_bytes()).sha256),
        }
    }

    #[test]
    fn a_resolution_round_trips_and_a_malformed_one_is_corrupt() {
        let list = vec![
            chose("a", Some("1"), Resolution::TakeTheirs),
            chose("gone", None, Resolution::KeepOurs),
        ];
        let json = resolutions_to_json(&list).unwrap();
        assert_eq!(resolutions_from_json(Some(&json)).unwrap(), list);
        assert_eq!(resolutions_to_json(&[]), None);
        assert!(resolutions_from_json(None).unwrap().is_empty());
        let bad = json!([{ "path": "a", "choice": "both", "base": "b", "sha256": null }]);
        assert!(resolutions_from_json(Some(&bad)).is_err());
    }

    #[test]
    fn only_choices_the_tree_still_holds_are_in_force_and_later_ones_win() {
        let t = tree(&[("a", "1"), ("b", "edited")]);
        let earlier = [
            chose("a", Some("0"), Resolution::KeepOurs),
            chose("b", Some("theirs"), Resolution::TakeTheirs),
            chose("gone", None, Resolution::TakeTheirs),
        ];
        let later = [chose("a", Some("1"), Resolution::TakeTheirs)];
        let kept = in_force(&t, &[&earlier, &later]);
        assert_eq!(
            kept,
            [
                chose("a", Some("1"), Resolution::TakeTheirs),
                chose("gone", None, Resolution::TakeTheirs),
            ]
        );
    }
}
