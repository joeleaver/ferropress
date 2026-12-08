//! The three-pane layout of a conflicted file (`docs/design/theme-editing-surface.md`,
//! section 6.1; the mockup's `.t3` rows): base, ours and theirs, aligned on the base.
//!
//! The alignment is diff3's: diff the base against ours and against theirs, and call a
//! base line *stable* where both diffs keep it, at the same offset from the last stable
//! line on each side. Stable lines are set once per row on all three sides. What lies
//! between two stable runs is a *chunk*, where one side or both moved off the base: its
//! lines are set row by row on each side, with gaps under the shorter sides. A chunk
//! where only ours moved is ours', only theirs moved is theirs', and both moving the
//! same way agree; both moving differently is the conflict.
//!
//! Long stable runs fold to three lines of context around each chunk. Lines compare
//! with their endings (a file that only gained a final newline did change) and show
//! without them. Pure, so tested here.

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// Stable lines kept beside a chunk when a run folds.
const CONTEXT: usize = 3;
/// The fewest lines a fold hides: folding fewer saves nothing.
const MIN_FOLD: usize = 3;

/// Which sides a chunk moved off the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Ours,
    Theirs,
    /// Both sides made the same change.
    Agreed,
    /// Both sides changed it, differently.
    Conflict,
}

impl Change {
    /// Whether ours moved off the base here.
    pub(crate) fn ours(self) -> bool {
        self != Change::Theirs
    }

    /// Whether theirs moved off the base here.
    pub(crate) fn theirs(self) -> bool {
        self != Change::Ours
    }
}

/// One line of one side: its number (from 1) and its text without the line ending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) num: usize,
    pub(crate) text: String,
}

/// One displayed row: base's, ours' and theirs' cell (`None` is a gap), and the
/// chunk it belongs to (`None` for a stable line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) cells: [Option<Line>; 3],
    pub(crate) change: Option<Change>,
}

/// What the pane shows, top to bottom: rows, or (with [`fold_by`]) any other lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Piece<T = Row> {
    Row(T),
    /// Stable rows folded away, shown on request.
    Fold(Vec<T>),
}

/// The lines of `text`, each with its ending (the key the diffs compare).
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// For each line of `base`, the line of `side` the diff keeps it as, if any.
fn matches(base: &[&str], side: &[&str]) -> Vec<Option<usize>> {
    let mut out = vec![None; base.len()];
    for op in capture_diff_slices(Algorithm::Myers, base, side) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for k in 0..len {
                out[old_index + k] = Some(new_index + k);
            }
        }
    }
    out
}

/// A side's line `i` (0-based) as shown.
fn line(side: &[&str], i: usize) -> Line {
    let text = side[i];
    let text = text.strip_suffix('\n').unwrap_or(text);
    Line {
        num: i + 1,
        text: text.strip_suffix('\r').unwrap_or(text).to_owned(),
    }
}

/// Which sides moved in a chunk, from its three line ranges.
fn classify(b: &[&str], o: &[&str], t: &[&str]) -> Change {
    if o == b {
        Change::Theirs
    } else if t == b {
        Change::Ours
    } else if o == t {
        Change::Agreed
    } else {
        Change::Conflict
    }
}

/// `base`, `ours` and `theirs` aligned on the base, unfolded.
pub(crate) fn align(base: &str, ours: &str, theirs: &str) -> Vec<Row> {
    let (b, o, t) = (lines(base), lines(ours), lines(theirs));
    let (mo, mt) = (matches(&b, &o), matches(&b, &t));
    let mut rows = Vec::new();
    let (mut ib, mut io, mut it) = (0usize, 0usize, 0usize);
    loop {
        // A stable run: base lines both sides keep, right where each side is now.
        let mut k = 0;
        while ib + k < b.len() && mo[ib + k] == Some(io + k) && mt[ib + k] == Some(it + k) {
            k += 1;
        }
        for j in 0..k {
            rows.push(Row {
                cells: [
                    Some(line(&b, ib + j)),
                    Some(line(&o, io + j)),
                    Some(line(&t, it + j)),
                ],
                change: None,
            });
        }
        (ib, io, it) = (ib + k, io + k, it + k);
        if ib == b.len() && io == o.len() && it == t.len() {
            return rows;
        }
        // A chunk: up to the next base line both sides keep (diffs keep lines in
        // order, so it lies past both sides' places), or to the end.
        let next = (ib..b.len()).find_map(|l| Some((l, mo[l]?, mt[l]?)));
        let (eb, eo, et) = next.unwrap_or((b.len(), o.len(), t.len()));
        let change = classify(&b[ib..eb], &o[io..eo], &t[it..et]);
        let height = (eb - ib).max(eo - io).max(et - it);
        for r in 0..height {
            let cell = |side: &[&str], from: usize, to: usize| {
                (from + r < to).then(|| line(side, from + r))
            };
            rows.push(Row {
                cells: [cell(&b, ib, eb), cell(&o, io, eo), cell(&t, it, et)],
                change: Some(change),
            });
        }
        (ib, io, it) = (eb, eo, et);
    }
}

/// `rows` with each long stable run folded to [`CONTEXT`] lines beside its chunks.
pub(crate) fn fold(rows: Vec<Row>) -> Vec<Piece> {
    fold_by(rows, |row| row.change.is_none())
}

/// `items` with each long run of `stable` ones folded to [`CONTEXT`] items beside
/// the others, as [`fold`] folds rows.
pub(crate) fn fold_by<T>(items: Vec<T>, stable: impl Fn(&T) -> bool) -> Vec<Piece<T>> {
    let mut out = Vec::new();
    let mut run: Vec<T> = Vec::new();
    let mut seen_change = false;
    for row in items {
        if stable(&row) {
            run.push(row);
            continue;
        }
        flush_run(&mut out, std::mem::take(&mut run), seen_change, true);
        seen_change = true;
        out.push(Piece::Row(row));
    }
    flush_run(&mut out, run, seen_change, false);
    out
}

/// One stable run: kept whole, or folded leaving context toward the chunk before it
/// (`after_change`) and the one after it (`before_change`).
fn flush_run<T>(out: &mut Vec<Piece<T>>, run: Vec<T>, after_change: bool, before_change: bool) {
    let head = if after_change { CONTEXT } else { 0 };
    let tail = if before_change { CONTEXT } else { 0 };
    if run.len() < head + tail + MIN_FOLD {
        out.extend(run.into_iter().map(Piece::Row));
        return;
    }
    let mut rest = run;
    let kept_tail = rest.split_off(rest.len() - tail);
    let hidden = rest.split_off(head);
    out.extend(rest.into_iter().map(Piece::Row));
    out.push(Piece::Fold(hidden));
    out.extend(kept_tail.into_iter().map(Piece::Row));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[&str]) -> String {
        lines.iter().map(|l| format!("{l}\n")).collect()
    }

    /// Each row as `[base, ours, theirs]` numbers (0 for a gap) and its change.
    fn shape(rows: &[Row]) -> Vec<([usize; 3], Option<Change>)> {
        rows.iter()
            .map(|r| {
                let n = |c: &Option<Line>| c.as_ref().map_or(0, |l| l.num);
                ([n(&r.cells[0]), n(&r.cells[1]), n(&r.cells[2])], r.change)
            })
            .collect()
    }

    #[test]
    fn a_line_both_sides_changed_is_the_conflict_and_a_theirs_insertion_faces_gaps() {
        let base = text(&["a", "b", "c", "d"]);
        let ours = text(&["a", "B-ours", "c", "d"]);
        let theirs = text(&["a", "B-theirs", "c", "new", "d"]);
        let rows = align(&base, &ours, &theirs);
        assert_eq!(
            shape(&rows),
            vec![
                ([1, 1, 1], None),
                ([2, 2, 2], Some(Change::Conflict)),
                ([3, 3, 3], None),
                ([0, 0, 4], Some(Change::Theirs)),
                ([4, 4, 5], None),
            ]
        );
        assert_eq!(rows[1].cells[1].as_ref().unwrap().text, "B-ours");
        assert_eq!(rows[1].cells[2].as_ref().unwrap().text, "B-theirs");
    }

    #[test]
    fn one_side_alone_moving_is_that_sides_and_the_same_move_agrees() {
        let base = text(&["a", "b", "c", "d", "e"]);
        let ours = text(&["a", "B", "c", "d", "E"]);
        let theirs = text(&["a", "b", "c", "d", "E"]);
        assert_eq!(
            shape(&align(&base, &ours, &theirs)),
            vec![
                ([1, 1, 1], None),
                ([2, 2, 2], Some(Change::Ours)),
                ([3, 3, 3], None),
                ([4, 4, 4], None),
                ([5, 5, 5], Some(Change::Agreed)),
            ]
        );
    }

    #[test]
    fn a_removal_leaves_gaps_where_the_line_was() {
        let base = text(&["a", "b", "c"]);
        let ours = text(&["a", "c"]);
        let theirs = base.clone();
        assert_eq!(
            shape(&align(&base, &ours, &theirs)),
            vec![
                ([1, 1, 1], None),
                ([2, 0, 2], Some(Change::Ours)),
                ([3, 2, 3], None),
            ]
        );
    }

    #[test]
    fn a_chunk_is_as_tall_as_its_longest_side() {
        let base = text(&["a", "b", "z"]);
        let ours = text(&["a", "o1", "o2", "o3", "z"]);
        let theirs = text(&["a", "t1", "z"]);
        assert_eq!(
            shape(&align(&base, &ours, &theirs)),
            vec![
                ([1, 1, 1], None),
                ([2, 2, 2], Some(Change::Conflict)),
                ([0, 3, 0], Some(Change::Conflict)),
                ([0, 4, 0], Some(Change::Conflict)),
                ([3, 5, 3], None),
            ]
        );
    }

    #[test]
    fn an_absent_side_is_all_gaps_and_an_ending_counts() {
        // Ours deleted the file: every base line is gone from ours.
        let base = text(&["a", "b"]);
        let rows = align(&base, "", &text(&["a", "B"]));
        assert_eq!(
            shape(&rows),
            vec![
                ([1, 0, 1], Some(Change::Conflict)),
                ([2, 0, 2], Some(Change::Conflict)),
            ]
        );
        // Only theirs lost the final newline: the last line changed, and reads the same.
        let rows = align("a\nb\n", "a\nb\n", "a\nb");
        assert_eq!(rows[1].change, Some(Change::Theirs));
        assert_eq!(rows[1].cells[2].as_ref().unwrap().text, "b");
    }

    #[test]
    fn long_stable_runs_fold_to_three_lines_of_context() {
        let base: Vec<String> = (1..=20).map(|n| n.to_string()).collect();
        let base: Vec<&str> = base.iter().map(String::as_str).collect();
        let mut ours = base.clone();
        ours[10] = "eleven";
        let pieces = fold(align(&text(&base), &text(&ours), &text(&base)));
        let shown: Vec<String> = pieces
            .iter()
            .map(|p| match p {
                Piece::Row(r) => r.cells[0].as_ref().unwrap().num.to_string(),
                Piece::Fold(rows) => format!("fold{}", rows.len()),
            })
            .collect();
        // Lines 1–7 fold, 8–10 lead into the change at 11, 12–14 follow it, 15–20 fold.
        assert_eq!(
            shown,
            ["fold7", "8", "9", "10", "11", "12", "13", "14", "fold6"]
        );
    }

    #[test]
    fn a_short_run_between_chunks_stays_whole() {
        let base = text(&["a", "1", "2", "3", "4", "5", "6", "7", "8", "z"]);
        let ours = text(&["A", "1", "2", "3", "4", "5", "6", "7", "8", "Z"]);
        let pieces = fold(align(&base, &ours, &base));
        // Eight stable lines between two changes: six of context, so two would fold.
        assert!(pieces.iter().all(|p| matches!(p, Piece::Row(_))));
        assert_eq!(pieces.len(), 10);
    }
}
