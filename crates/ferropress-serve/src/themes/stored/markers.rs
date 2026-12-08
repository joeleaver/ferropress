//! A draft write must not leave a conflict's markers in the file it settles
//! (`docs/design/theme-editing.md`, section 3.4, step 4; the surface's section 6.1: "saving
//! is refused while any remain").
//!
//! Writing a conflicted file resolves it with what was written, so a proposed merge written
//! back with its `<<<<<<< ours` / `=======` / `>>>>>>> theirs` lines still in it would
//! settle the conflict with the clash unsettled, and publish it. The admin's merge editor
//! keeps Save off while markers remain; this holds every writer to the same rule, MCP's
//! `write_theme_files` included, with the one shared test
//! ([`markers_left`](ferropress_core::theme_conflict_markers::markers_left)): a marker line
//! counts only when the file holds more lines of that marker than either side of the
//! conflict does, so a file that holds such lines of its own can still be written.
//!
//! The rule applies only at a path the draft holds a conflict for, open or resolved with its
//! sides kept; any other file may hold whatever lines it likes.

use std::collections::BTreeMap;

use ferropress_core::theme_conflict_markers::{has_marker_lines, markers_left};

use super::StoredThemes;
use super::blobs::read_entry;
use super::draft::FileChange;
use super::error::{Result, StoredThemeError};
use super::merge::{FileConflict, same};
use super::records::Draft;
use crate::themes::gate::Issue;

/// The text of each side of the conflicts a write may settle with marker lines, read before
/// the write's transaction (whose edit cannot read blobs), keyed by path.
#[derive(Debug, Default)]
pub(super) struct ConflictTexts {
    by_path: BTreeMap<String, Sides>,
}

/// One conflict's ours and theirs, as the sides it was read from and their text.
#[derive(Debug)]
struct Sides {
    conflict: FileConflict,
    ours: String,
    theirs: String,
}

/// The conflict the draft holds at `path`: open, or resolved with its sides kept.
fn held_at(draft: &Draft, path: &str) -> Result<Option<FileConflict>> {
    if let Some(open) = draft.conflict_list()?.into_iter().find(|c| c.path == path) {
        return Ok(Some(open));
    }
    Ok(draft.resolved_conflict(path).cloned())
}

/// The text a write puts at its path, if it writes text holding a marker line.
fn marked_text(change: &FileChange) -> Option<(&str, &str)> {
    let FileChange::Write { path, content } = change else {
        return None;
    };
    let text = std::str::from_utf8(content).ok()?;
    has_marker_lines(text).then_some((path.as_str(), text))
}

impl StoredThemes {
    /// The sides of every conflict of `theme_id`'s draft that `changes` writes marker lines
    /// at. Nothing is read when no write holds a marker line, which is nearly always.
    pub(super) async fn conflict_texts(
        &self,
        theme_id: &str,
        changes: &[FileChange],
    ) -> Result<ConflictTexts> {
        let marked: Vec<&str> = changes
            .iter()
            .filter_map(marked_text)
            .map(|(path, _)| path)
            .collect();
        let mut texts = ConflictTexts::default();
        if marked.is_empty() {
            return Ok(texts);
        }
        let Some(draft) = self.draft(theme_id).await? else {
            return Ok(texts);
        };
        for path in marked {
            let Some(conflict) = held_at(&draft, path)? else {
                continue;
            };
            let ours = self.side_text(path, &conflict.ours).await?;
            let theirs = self.side_text(path, &conflict.theirs).await?;
            texts.by_path.insert(
                path.to_owned(),
                Sides {
                    conflict,
                    ours,
                    theirs,
                },
            );
        }
        Ok(texts)
    }

    /// A side's text: empty where the side lacks the file, and its UTF-8 reading otherwise
    /// (a side that is not text holds no marker line).
    async fn side_text(&self, path: &str, side: &Option<super::tree::TreeEntry>) -> Result<String> {
        let Some(entry) = side else {
            return Ok(String::new());
        };
        let bytes = read_entry(self.blobs.as_ref(), path, entry).await?;
        Ok(String::from_utf8(bytes).unwrap_or_default())
    }
}

/// Refuse `changes` on `draft` (as the write's transaction read it) if one writes a
/// conflict's markers into the file it settles (module docs), listing each marker line
/// left. `texts` are the sides read before the transaction; a conflict whose sides they
/// don't hold means the draft moved since, and the write is refused as stale.
pub(super) fn check_markers(
    theme_id: &str,
    draft: &Draft,
    changes: &[FileChange],
    texts: &ConflictTexts,
) -> Result<()> {
    let mut problems = Vec::new();
    for (path, text) in changes.iter().filter_map(marked_text) {
        let Some(conflict) = held_at(draft, path)? else {
            continue;
        };
        let sides = texts.by_path.get(path).filter(|s| {
            same(s.conflict.ours.as_ref(), conflict.ours.as_ref())
                && same(s.conflict.theirs.as_ref(), conflict.theirs.as_ref())
        });
        let Some(sides) = sides else {
            return Err(StoredThemeError::Conflict(format!(
                "the draft of {theme_id} changed while {path} was being written; read it \
                 again and write once more"
            )));
        };
        problems.extend(
            markers_left(text, &sides.ours, &sides.theirs)
                .into_iter()
                .map(|line| {
                    Issue::error(
                        "conflict-markers",
                        format!(
                            "{path} line {line} is a conflict marker; keep the lines you want \
                             from each side and delete the markers before writing it"
                        ),
                    )
                    .in_file(path, Some(line))
                }),
        );
    }
    if problems.is_empty() {
        return Ok(());
    }
    let mut paths: Vec<&str> = problems.iter().filter_map(|p| p.path.as_deref()).collect();
    paths.dedup();
    Err(StoredThemeError::InvalidInput {
        message: format!(
            "{} still holds conflict markers, so it would settle the conflict unsettled",
            paths.join(", ")
        ),
        field: (paths.len() == 1).then(|| paths[0].to_owned()),
        problems,
    })
}
