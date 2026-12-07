//! The side-by-side layout of a unified diff (`docs/design/theme-editing-surface.md`,
//! section 6.2; the mockup's `.sl` rows): the old file on the left, the new one on the
//! right, one row per line.
//!
//! A unified diff writes a change as its removed lines, then the added lines that
//! replaced them. Side by side, each run of removed lines sits beside the run of added
//! lines that follows it, paired in order; the longer run's extra lines face a gap, so a
//! pure addition reads as an addition and a pure removal as a removal. Context lines sit
//! on both sides, and each hunk header spans the row. Pure, so tested here.

use super::patch::{DiffLine, LineKind};

/// What one cell of a side-by-side row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cell {
    /// A line both sides share.
    Same(usize, String),
    /// A line only the old side has.
    Del(usize, String),
    /// A line only the new side has.
    Add(usize, String),
    /// No line on this side: the other side's line was added or removed.
    Gap,
}

/// One displayed row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// A hunk header (`@@ -a,b +c,d @@ …`), across both sides.
    Hunk(String),
    /// The old side's cell, then the new side's.
    Pair(Cell, Cell),
}

/// `lines` (from [`super::patch::parse`]) laid out side by side.
pub(crate) fn pair(lines: &[DiffLine]) -> Vec<Row> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut dels: Vec<Cell> = Vec::new();
    let mut adds: Vec<Cell> = Vec::new();
    for line in lines {
        match line.kind {
            LineKind::Del => {
                // A removal after additions starts a new change: the earlier one is done.
                if !adds.is_empty() {
                    flush(&mut rows, &mut dels, &mut adds);
                }
                dels.push(Cell::Del(line.old.unwrap_or(0), line.text.clone()));
            }
            LineKind::Add => adds.push(Cell::Add(line.new.unwrap_or(0), line.text.clone())),
            LineKind::Context => {
                flush(&mut rows, &mut dels, &mut adds);
                rows.push(Row::Pair(
                    Cell::Same(line.old.unwrap_or(0), line.text.clone()),
                    Cell::Same(line.new.unwrap_or(0), line.text.clone()),
                ));
            }
            LineKind::Hunk => {
                flush(&mut rows, &mut dels, &mut adds);
                rows.push(Row::Hunk(line.text.clone()));
            }
        }
    }
    flush(&mut rows, &mut dels, &mut adds);
    rows
}

/// One change, paired: removed and added lines row by row, gaps facing the longer
/// run's extra lines.
fn flush(rows: &mut Vec<Row>, dels: &mut Vec<Cell>, adds: &mut Vec<Cell>) {
    let n = dels.len().max(adds.len());
    let mut left = dels.drain(..);
    let mut right = adds.drain(..);
    for _ in 0..n {
        rows.push(Row::Pair(
            left.next().unwrap_or(Cell::Gap),
            right.next().unwrap_or(Cell::Gap),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::super::patch::{parse, unified};
    use super::*;

    fn same(o: usize, n: usize, t: &str) -> Row {
        Row::Pair(Cell::Same(o, t.into()), Cell::Same(n, t.into()))
    }

    #[test]
    fn a_replacement_pairs_its_lines_and_the_extra_additions_face_gaps() {
        let rows = pair(&parse(&unified(
            "a {\n  size: 1;\n  edge: 6;\n}\n",
            "a {\n  size: 2;\n  line: 1.2;\n  gap: 1;\n  edge: 6;\n}\n",
        )));
        assert_eq!(
            rows,
            vec![
                Row::Hunk("@@ -1,4 +1,6 @@".into()),
                same(1, 1, "a {"),
                Row::Pair(
                    Cell::Del(2, "  size: 1;".into()),
                    Cell::Add(2, "  size: 2;".into())
                ),
                Row::Pair(Cell::Gap, Cell::Add(3, "  line: 1.2;".into())),
                Row::Pair(Cell::Gap, Cell::Add(4, "  gap: 1;".into())),
                same(3, 5, "  edge: 6;"),
                same(4, 6, "}"),
            ]
        );
    }

    #[test]
    fn a_longer_removal_leaves_gaps_on_the_new_side() {
        let rows = pair(&parse(&unified(
            "<footer>\n  <p>\n    year\n  </p>\n</footer>\n",
            "<footer>\n  <p>year</p>\n  menu\n</footer>\n",
        )));
        assert_eq!(
            rows[2..6],
            [
                Row::Pair(
                    Cell::Del(2, "  <p>".into()),
                    Cell::Add(2, "  <p>year</p>".into())
                ),
                Row::Pair(
                    Cell::Del(3, "    year".into()),
                    Cell::Add(3, "  menu".into())
                ),
                Row::Pair(Cell::Del(4, "  </p>".into()), Cell::Gap),
                same(5, 4, "</footer>"),
            ]
        );
    }

    #[test]
    fn a_pure_addition_and_a_pure_removal_each_face_gaps() {
        let added = pair(&parse(&unified("one\n", "one\ntwo\n")));
        assert_eq!(added[2], Row::Pair(Cell::Gap, Cell::Add(2, "two".into())));
        let removed = pair(&parse(&unified("one\ntwo\n", "two\n")));
        assert_eq!(removed[1], Row::Pair(Cell::Del(1, "one".into()), Cell::Gap));
    }

    #[test]
    fn changes_in_separate_hunks_never_pair_across_them() {
        let old: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let new = old.replace("2\n", "two\n").replacen("19\n", "", 1);
        let rows = pair(&parse(&unified(&old, &new)));
        let hunks = rows.iter().filter(|r| matches!(r, Row::Hunk(_))).count();
        assert_eq!(hunks, 2);
        // The second hunk's removal faces a gap, not the first hunk's addition.
        assert!(rows.contains(&Row::Pair(Cell::Del(19, "19".into()), Cell::Gap)));
        assert!(rows.contains(&Row::Pair(
            Cell::Del(2, "2".into()),
            Cell::Add(2, "two".into())
        )));
    }

    #[test]
    fn a_removal_after_an_addition_starts_its_own_change() {
        // Not what `unified` writes, but a hand-made patch may: `+x` then `-y`.
        let lines = parse("@@ -1,2 +1,2 @@\n a\n+x\n-y\n");
        assert_eq!(
            pair(&lines)[2..],
            [
                Row::Pair(Cell::Gap, Cell::Add(2, "x".into())),
                Row::Pair(Cell::Del(2, "y".into()), Cell::Gap),
            ]
        );
    }
}
