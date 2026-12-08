//! The line-level three-way merge of a conflicted text file (`docs/design/theme-editing.md`,
//! section 9, P3): from the stored base bytes, ours and theirs, propose a resolution.
//!
//! It is diff3's merge, as git does it. Each side is diffed against the base line by line;
//! the changed regions ("hunks") of both sides are laid on the base, and regions that
//! overlap or touch form one **chunk**:
//!
//! - a chunk only one side changed takes that side's lines;
//! - a chunk both sides changed the same way takes those lines once;
//! - otherwise the chunk is a **conflict**, written with git's markers:
//!
//!   ```text
//!   <<<<<<< ours
//!   (our lines)
//!   =======
//!   (their lines)
//!   >>>>>>> theirs
//!   ```
//!
//!   Lines both sides open or close the chunk with are written once, outside the markers.
//!
//! Changes that touch without overlapping (one side edits line 3, the other line 4, or
//! inserts right after it) conflict, as in git: lines next to each other are often one
//! thought, and a person should see both. Lines keep their own endings, so CRLF files
//! merge as CRLF, and a last line without a newline stays without one unless a marker has
//! to follow it. Markers end with the files' own line ending.
//!
//! Pure, and text only: the caller decides a file is text (`super::conflict_sides`), and a
//! binary file is never merged.

use std::ops::Range;

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// The label after `<<<<<<<`.
pub const OURS_LABEL: &str = "ours";
/// The label after `>>>>>>>`.
pub const THEIRS_LABEL: &str = "theirs";

/// A proposed resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMerge {
    /// The merged file, holding git-style conflict markers where `conflicts > 0`.
    pub text: String,
    /// How many marked conflicts `text` holds; 0 for a clean merge.
    pub conflicts: usize,
}

impl LineMerge {
    /// Whether both sides' changes merged with no conflict.
    pub fn is_clean(&self) -> bool {
        self.conflicts == 0
    }
}

/// One side's changed region: `base` lines replaced by `side` lines.
#[derive(Debug, Clone)]
struct Hunk {
    theirs: bool,
    base: Range<usize>,
    side: Range<usize>,
}

impl Hunk {
    /// How many lines the hunk adds to the side (negative when it removes).
    fn growth(&self) -> isize {
        self.side.len() as isize - self.base.len() as isize
    }
}

/// Merge `ours` and `theirs`, both made from `base` (module docs). An absent base (both
/// sides added the file) is the empty text.
pub fn merge_lines(base: &str, ours: &str, theirs: &str) -> LineMerge {
    let (b, o, t) = (lines(base), lines(ours), lines(theirs));
    let eol = line_ending(&[&o, &t, &b]);
    let mut hunks: Vec<Hunk> = hunks_of(&b, &o, false);
    hunks.extend(hunks_of(&b, &t, true));
    hunks.sort_by_key(|h| (h.base.start, h.base.end));

    let mut out = Output {
        text: String::new(),
        eol,
    };
    let mut conflicts = 0;
    // Each side's offset from base positions to its own, before the current chunk.
    let (mut ours_shift, mut theirs_shift) = (0isize, 0isize);
    let mut at = 0;
    let mut i = 0;
    while i < hunks.len() {
        let (lo, mut hi) = (hunks[i].base.start, hunks[i].base.end);
        let mut j = i + 1;
        while j < hunks.len() && hunks[j].base.start <= hi {
            hi = hi.max(hunks[j].base.end);
            j += 1;
        }
        let chunk = &hunks[i..j];
        out.lines(&b[at..lo]);
        let (ours_growth, theirs_growth) = chunk.iter().fold((0, 0), |(o, t), h| {
            if h.theirs {
                (o, t + h.growth())
            } else {
                (o + h.growth(), t)
            }
        });
        let ours_part = &o[shifted(lo, ours_shift)..shifted(hi, ours_shift + ours_growth)];
        let theirs_part = &t[shifted(lo, theirs_shift)..shifted(hi, theirs_shift + theirs_growth)];
        let ours_changed = chunk.iter().any(|h| !h.theirs);
        let theirs_changed = chunk.iter().any(|h| h.theirs);
        if !theirs_changed || ours_part == theirs_part {
            out.lines(ours_part);
        } else if !ours_changed {
            out.lines(theirs_part);
        } else {
            out.conflict(ours_part, theirs_part);
            conflicts += 1;
        }
        ours_shift += ours_growth;
        theirs_shift += theirs_growth;
        at = hi;
        i = j;
    }
    out.lines(&b[at..]);
    LineMerge {
        text: out.text,
        conflicts,
    }
}

/// The merged text being written.
struct Output {
    text: String,
    eol: &'static str,
}

impl Output {
    fn lines(&mut self, lines: &[&str]) {
        for line in lines {
            self.text.push_str(line);
        }
    }

    /// A conflict between `ours` and `theirs`, the lines they share at either end written
    /// once outside the markers.
    fn conflict(&mut self, ours: &[&str], theirs: &[&str]) {
        let prefix = ours.iter().zip(theirs).take_while(|(a, b)| a == b).count();
        let room = ours.len().min(theirs.len()) - prefix;
        let suffix = ours
            .iter()
            .rev()
            .zip(theirs.iter().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        self.lines(&ours[..prefix]);
        self.marker(&format!("<<<<<<< {OURS_LABEL}"));
        self.lines(&ours[prefix..ours.len() - suffix]);
        self.marker("=======");
        self.lines(&theirs[prefix..theirs.len() - suffix]);
        self.marker(&format!(">>>>>>> {THEIRS_LABEL}"));
        self.lines(&ours[ours.len() - suffix..]);
    }

    /// A marker line, on a line of its own.
    fn marker(&mut self, marker: &str) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push_str(self.eol);
        }
        self.text.push_str(marker);
        self.text.push_str(self.eol);
    }
}

/// `text`'s lines, each with its ending (`\n` or `\r\n`); the last may have none.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The line ending of the first line that has one, in the first of `sides` with any; `\n`
/// when no line ends.
fn line_ending(sides: &[&[&str]]) -> &'static str {
    let first = sides
        .iter()
        .flat_map(|lines| lines.iter())
        .find(|line| line.ends_with('\n'));
    match first {
        Some(line) if line.ends_with("\r\n") => "\r\n",
        _ => "\n",
    }
}

/// The changed regions of `side` against `base`: runs of changes between equal lines.
fn hunks_of(base: &[&str], side: &[&str], theirs: bool) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, base, side) {
        if let DiffOp::Equal { .. } = op {
            continue;
        }
        let (b, s) = (op.old_range(), op.new_range());
        match hunks.last_mut() {
            Some(last) if last.base.end == b.start && last.side.end == s.start => {
                last.base.end = b.end;
                last.side.end = s.end;
            }
            _ => hunks.push(Hunk {
                theirs,
                base: b,
                side: s,
            }),
        }
    }
    hunks
}

/// A base position moved by a side's `shift`.
fn shifted(at: usize, shift: isize) -> usize {
    usize::try_from(at as isize + shift).expect("a side's position is never before its start")
}

#[cfg(test)]
#[path = "line_merge_tests.rs"]
mod tests;
