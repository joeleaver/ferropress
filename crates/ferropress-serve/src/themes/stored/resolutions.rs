//! Conflict resolutions as records (`docs/design/theme-editing.md`, sections 3.4 and 3.5).
//!
//! When a person resolves a conflicted file (keep ours, take theirs, or write it), the draft
//! records the choice: the path, which side (or an edit), the base the draft was being
//! rebased onto, the version chosen (a blob hash, or absence), and the conflict's three
//! sides as the draft held them. The sides stay on the draft until it publishes, so a
//! choice can be changed back exactly, the draft's own version of the file included, even
//! though the draft's tree no longer holds it. The draft names their blobs, so they keep
//! their references while it does ([`Draft::blobs`]).
//!
//! Publishing the draft copies the side choices (not edits, and not the sides) into the
//! revision, and every later revision carries forward the ones still **in force**: the
//! choices whose path still holds the version chosen. A later change to that file (an edit,
//! a deploy that moves it on) ends the choice.
//!
//! The deploy rebase reads them. A file a person chose is a file a person decided, so when a
//! later deploy takes it back to an older version, the rebase waits for a person ("older
//! version", step 3) even if the theme's live tree is otherwise exactly its files. Without
//! the record, "take theirs" made the theme look unedited, and an unedited theme follows its
//! files with no hold.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value as Json, json};

use super::error::{Result, StoredThemeError};
use super::merge::{FileConflict, conflicts_from_json, conflicts_to_json, same};
use super::records::Draft;
use super::tree::{Tree, TreeEntry};

/// How to resolve one conflicted file (`resolve_theme_conflicts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Keep our version (the live edit, or the draft's).
    KeepOurs,
    /// Take the files' version.
    TakeTheirs,
}

/// What a person made of a conflicted file, as recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Kept our version.
    KeepOurs,
    /// Took theirs.
    TakeTheirs,
    /// Wrote a version that is neither side (an edit, a merge, or a reset to a base version
    /// that differs from both; a write that equals a side records that side): the draft's
    /// record only, as a revision records only the choice of a side.
    Edited,
}

impl Choice {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KeepOurs => "keep_ours",
            Self::TakeTheirs => "take_theirs",
            Self::Edited => "edited",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "keep_ours" => Some(Self::KeepOurs),
            "take_theirs" => Some(Self::TakeTheirs),
            "edited" => Some(Self::Edited),
            _ => None,
        }
    }
}

impl From<Resolution> for Choice {
    fn from(r: Resolution) -> Self {
        match r {
            Resolution::KeepOurs => Self::KeepOurs,
            Resolution::TakeTheirs => Self::TakeTheirs,
        }
    }
}

/// A person's resolution of one conflicted file, as the draft and the revisions record it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictResolution {
    pub path: String,
    pub choice: Choice,
    /// The base the draft was rebased onto when the person chose (the one a publish of it
    /// sits on): a record of the moment of the choice, for history. It is not the base of
    /// the revision that carries the choice later, and nothing decides by it; whether a
    /// choice is in force depends only on [`sha256`](Self::sha256).
    pub base: String,
    /// The SHA-256 of the version chosen; `None` when the choice was the file's absence.
    pub sha256: Option<String>,
    /// The conflict's sides (base, ours as the draft held it, theirs), so the choice can be
    /// changed: on the draft's records, until it publishes. A revision's never carry them,
    /// nor do a draft's written before they were kept.
    pub conflict: Option<FileConflict>,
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
            choice: choice.into(),
            base: base.to_owned(),
            sha256: chosen.as_ref().map(|e| e.sha256.clone()),
            conflict: Some(conflict.clone()),
        }
    }

    /// The resolution of `conflict` by writing `written` (`None`: deleting the file), in a
    /// draft that publishes onto `base`. Writing exactly one side's version is choosing that
    /// side; anything else is an edit.
    pub fn written(conflict: &FileConflict, written: Option<&TreeEntry>, base: &str) -> Self {
        let choice = if same(written, conflict.ours.as_ref()) {
            Choice::KeepOurs
        } else if same(written, conflict.theirs.as_ref()) {
            Choice::TakeTheirs
        } else {
            Choice::Edited
        };
        Self {
            path: conflict.path.clone(),
            choice,
            base: base.to_owned(),
            sha256: written.map(|e| e.sha256.clone()),
            conflict: Some(conflict.clone()),
        }
    }

    /// Whether `tree` still holds the version chosen at the path.
    pub fn holds_in(&self, tree: &Tree) -> bool {
        tree.get(&self.path).map(|e: &TreeEntry| e.sha256.as_str()) == self.sha256.as_deref()
    }

    /// Whether this choice already answers `conflict`: the draft kept the sides it chose
    /// between, and they ask the same question at the same path, the same base against the
    /// same theirs. A newer deploy that leaves a resolved file as the deploy before it had it
    /// asks nothing new (`super::draft_rebase`, `super::conflict_sides`); one that moves the
    /// file on asks again. A choice recorded before the sides were kept answers nothing.
    pub fn answers(&self, conflict: &FileConflict) -> bool {
        self.path == conflict.path
            && self.conflict.as_ref().is_some_and(|kept| {
                same(kept.base.as_ref(), conflict.base.as_ref())
                    && same(kept.theirs.as_ref(), conflict.theirs.as_ref())
            })
    }

    /// What a revision published from the draft records of this choice: a side chosen,
    /// without the sides; nothing for an edit.
    pub(super) fn for_revision(&self) -> Option<Self> {
        (self.choice != Choice::Edited).then(|| Self {
            conflict: None,
            ..self.clone()
        })
    }

    fn to_json(&self) -> Json {
        let mut record = json!({
            "path": self.path,
            "choice": self.choice.as_str(),
            "base": self.base,
            "sha256": self.sha256,
        });
        if let Some(conflict) = &self.conflict {
            record["conflict"] = conflict.to_json();
        }
        record
    }

    fn from_json(value: &Json) -> Option<Self> {
        Some(Self {
            path: value.get("path")?.as_str()?.to_owned(),
            choice: Choice::parse(value.get("choice")?.as_str()?)?,
            base: value.get("base")?.as_str()?.to_owned(),
            sha256: match value.get("sha256")? {
                Json::Null => None,
                Json::String(s) => Some(s.clone()),
                _ => return None,
            },
            conflict: match value.get("conflict") {
                None => None,
                Some(c) => Some(FileConflict::from_json(c)?),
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

impl Draft {
    /// Every blob the draft names: its tree's, and the sides of the conflicts it resolved,
    /// which it keeps until it publishes (module docs). Its reference counts are these.
    pub(super) fn blobs(&self) -> BTreeSet<&str> {
        let mut blobs = self.tree.blobs();
        let sides = self
            .resolutions
            .iter()
            .filter_map(|r| r.conflict.as_ref())
            .flat_map(|c| [&c.base, &c.ours, &c.theirs])
            .flatten();
        blobs.extend(sides.map(|e| e.sha256.as_str()));
        blobs
    }

    /// The conflict resolved at `path` whose sides the draft still keeps, if any.
    pub fn resolved_conflict(&self, path: &str) -> Option<&FileConflict> {
        self.resolutions
            .iter()
            .find(|r| r.path == path)
            .and_then(|r| r.conflict.as_ref())
    }

    /// Settle the conflicts at `paths` after a write put the draft's tree there (a write, a
    /// delete or a reset: "keep ours, take theirs, or edit", section 3.4, step 4). An open
    /// conflict leaves the list and is recorded as resolved by what was written; a resolved
    /// one keeps its sides and records the new version. Other paths are left alone.
    pub(super) fn settle_written<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        let mut open = conflicts_from_json(self.conflicts.as_ref())?;
        let base = self.publish_base().to_owned();
        for path in paths {
            let conflict = match open.iter().position(|c| c.path == path) {
                Some(at) => open.remove(at),
                None => match self.resolved_conflict(path) {
                    Some(c) => c.clone(),
                    None => continue,
                },
            };
            let written = ConflictResolution::written(&conflict, self.tree.get(path), &base);
            self.resolutions.retain(|r| r.path != path);
            self.resolutions.push(written);
        }
        self.conflicts = conflicts_to_json(&open);
        Ok(())
    }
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

    fn entry(body: &str) -> Option<TreeEntry> {
        Some(TreeEntry::of(body.as_bytes()))
    }

    fn chose(path: &str, body: Option<&str>, choice: Choice) -> ConflictResolution {
        ConflictResolution {
            path: path.to_owned(),
            choice,
            base: "b".to_owned(),
            sha256: body.map(|b| TreeEntry::of(b.as_bytes()).sha256),
            conflict: None,
        }
    }

    fn conflict(path: &str) -> FileConflict {
        FileConflict {
            path: path.to_owned(),
            base: entry("base"),
            ours: entry("ours"),
            theirs: entry("theirs"),
            source: Default::default(),
        }
    }

    #[test]
    fn a_resolution_round_trips_and_a_malformed_one_is_corrupt() {
        let list = vec![
            chose("a", Some("1"), Choice::TakeTheirs),
            chose("gone", None, Choice::KeepOurs),
            ConflictResolution::written(&conflict("e"), entry("mine").as_ref(), "b"),
        ];
        let json = resolutions_to_json(&list).unwrap();
        assert_eq!(resolutions_from_json(Some(&json)).unwrap(), list);
        assert_eq!(resolutions_to_json(&[]), None);
        assert!(resolutions_from_json(None).unwrap().is_empty());
        let bad = json!([{ "path": "a", "choice": "both", "base": "b", "sha256": null }]);
        assert!(resolutions_from_json(Some(&bad)).is_err());
        let bad = json!([{ "path": "a", "choice": "edited", "base": "b", "sha256": null,
                           "conflict": { "path": "a" } }]);
        assert!(resolutions_from_json(Some(&bad)).is_err());
    }

    #[test]
    fn only_choices_the_tree_still_holds_are_in_force_and_later_ones_win() {
        let t = tree(&[("a", "1"), ("b", "edited")]);
        let earlier = [
            chose("a", Some("0"), Choice::KeepOurs),
            chose("b", Some("theirs"), Choice::TakeTheirs),
            chose("gone", None, Choice::TakeTheirs),
        ];
        let later = [chose("a", Some("1"), Choice::TakeTheirs)];
        let kept = in_force(&t, &[&earlier, &later]);
        assert_eq!(
            kept,
            [
                chose("a", Some("1"), Choice::TakeTheirs),
                chose("gone", None, Choice::TakeTheirs),
            ]
        );
    }

    #[test]
    fn writing_a_sides_version_chooses_that_side_and_anything_else_is_an_edit() {
        let c = conflict("x");
        let of = |body: Option<&str>| {
            ConflictResolution::written(&c, body.map(|b| TreeEntry::of(b.as_bytes())).as_ref(), "b")
                .choice
        };
        assert_eq!(of(Some("ours")), Choice::KeepOurs);
        assert_eq!(of(Some("theirs")), Choice::TakeTheirs);
        assert_eq!(of(Some("base")), Choice::Edited);
        assert_eq!(of(None), Choice::Edited);
        let edit = ConflictResolution::written(&c, entry("mine").as_ref(), "b");
        assert_eq!(edit.for_revision(), None, "a revision records only sides");
        let kept = ConflictResolution::of(&c, Resolution::KeepOurs, "b");
        assert_eq!(
            kept.for_revision(),
            Some(ConflictResolution {
                conflict: None,
                ..kept.clone()
            })
        );
    }
}
