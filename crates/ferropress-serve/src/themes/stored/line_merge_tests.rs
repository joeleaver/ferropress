//! The line merge's cases: clean merges, conflicts with markers, the edges of a file, line
//! endings, and files without a final newline.

use super::*;

fn merged(base: &str, ours: &str, theirs: &str) -> (String, usize) {
    let m = merge_lines(base, ours, theirs);
    (m.text, m.conflicts)
}

const BASE: &str = "a\nb\nc\nd\ne\nf\ng\n";

#[test]
fn changes_to_different_lines_merge_cleanly() {
    let ours = "a\nB\nc\nd\ne\nf\ng\n";
    let theirs = "a\nb\nc\nd\ne\nF\ng\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        ("a\nB\nc\nd\ne\nF\ng\n".into(), 0)
    );
    assert!(merge_lines(BASE, ours, theirs).is_clean());
}

#[test]
fn insertions_and_deletions_on_each_side_merge_cleanly() {
    // Ours deletes c and adds a line after e; theirs adds two lines after a and deletes g.
    let ours = "a\nb\nd\ne\nnew\nf\ng\n";
    let theirs = "a\nx\ny\nb\nc\nd\ne\nf\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        ("a\nx\ny\nb\nd\ne\nnew\nf\n".into(), 0)
    );
}

#[test]
fn one_side_unchanged_takes_the_other_side_exactly() {
    let theirs = "z\na\nc\nd\n";
    assert_eq!(merged(BASE, BASE, theirs), (theirs.into(), 0));
    assert_eq!(merged(BASE, theirs, BASE), (theirs.into(), 0));
}

#[test]
fn the_same_change_on_both_sides_is_taken_once() {
    let both = "a\nb\nC\nd\ne\nf\ng\n";
    assert_eq!(merged(BASE, both, both), (both.into(), 0));
    let ours = "a\nb\nC\nd\ne\nf\nG\n";
    assert_eq!(merged(BASE, ours, both), (ours.into(), 0));
}

#[test]
fn overlapping_changes_conflict_with_markers() {
    let ours = "a\nb\nours c\nd\ne\nf\ng\n";
    let theirs = "a\nb\ntheirs c\nd\ne\nF\ng\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        (
            "a\nb\n<<<<<<< ours\nours c\n=======\ntheirs c\n>>>>>>> theirs\nd\ne\nF\ng\n".into(),
            1
        )
    );
}

#[test]
fn several_conflicts_are_counted_and_clean_parts_between_them_merge() {
    let ours = "A1\nb\nc\nD1\ne\nf\ng\n";
    let theirs = "A2\nb\nC\nD2\ne\nf\nG\n";
    let (text, conflicts) = merged(BASE, ours, theirs);
    assert_eq!(conflicts, 2);
    assert_eq!(
        text,
        "<<<<<<< ours\nA1\n=======\nA2\n>>>>>>> theirs\nb\n\
         <<<<<<< ours\nc\nD1\n=======\nC\nD2\n>>>>>>> theirs\ne\nf\nG\n"
    );
}

#[test]
fn lines_both_sides_share_at_the_ends_of_a_conflict_are_written_once() {
    let ours = "a\nb\nsame\nours\nalso\ne\nf\ng\n";
    let theirs = "a\nb\nsame\ntheirs\nalso\ne\nf\ng\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        (
            "a\nb\nsame\n<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\nalso\ne\nf\ng\n"
                .into(),
            1
        )
    );
}

#[test]
fn changes_to_neighbouring_lines_conflict_as_in_git() {
    let ours = "a\nb\nC\nd\ne\nf\ng\n";
    let theirs = "a\nb\nc\nD\ne\nf\ng\n";
    let (text, conflicts) = merged(BASE, ours, theirs);
    assert_eq!(conflicts, 1);
    assert_eq!(
        text,
        "a\nb\n<<<<<<< ours\nC\nd\n=======\nc\nD\n>>>>>>> theirs\ne\nf\ng\n"
    );
    // Two insertions at the same place conflict too.
    let (text, conflicts) = merged("a\nb\n", "a\nmine\nb\n", "a\nyours\nb\n");
    assert_eq!(conflicts, 1);
    assert_eq!(
        text,
        "a\n<<<<<<< ours\nmine\n=======\nyours\n>>>>>>> theirs\nb\n"
    );
}

#[test]
fn edits_at_the_start_and_the_end_of_the_file() {
    // Clean: ours edits the first line, theirs the last.
    let ours = "A\nb\nc\nd\ne\nf\ng\n";
    let theirs = "a\nb\nc\nd\ne\nf\nG\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        ("A\nb\nc\nd\ne\nf\nG\n".into(), 0)
    );
    // Clean: ours prepends a line, theirs appends one.
    let ours = "first\na\nb\nc\nd\ne\nf\ng\n";
    let theirs = "a\nb\nc\nd\ne\nf\ng\nlast\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        ("first\na\nb\nc\nd\ne\nf\ng\nlast\n".into(), 0)
    );
    // Conflicts at both ends.
    let ours = "A1\nb\nc\nd\ne\nf\nG1\n";
    let theirs = "A2\nb\nc\nd\ne\nf\nG2\n";
    assert_eq!(
        merged(BASE, ours, theirs),
        (
            "<<<<<<< ours\nA1\n=======\nA2\n>>>>>>> theirs\nb\nc\nd\ne\nf\n\
             <<<<<<< ours\nG1\n=======\nG2\n>>>>>>> theirs\n"
                .into(),
            2
        )
    );
}

#[test]
fn crlf_files_merge_as_crlf_with_crlf_markers() {
    let base = "a\r\nb\r\nc\r\nd\r\ne\r\n";
    let ours = "A\r\nb\r\nc\r\nd\r\ne\r\n";
    let theirs = "a\r\nb\r\nc\r\nd\r\nE\r\n";
    assert_eq!(
        merged(base, ours, theirs),
        ("A\r\nb\r\nc\r\nd\r\nE\r\n".into(), 0)
    );
    let ours = "a\r\nb\r\nours\r\nd\r\ne\r\n";
    let theirs = "a\r\nb\r\ntheirs\r\nd\r\ne\r\n";
    let (text, conflicts) = merged(base, ours, theirs);
    assert_eq!(conflicts, 1);
    assert_eq!(
        text,
        "a\r\nb\r\n<<<<<<< ours\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> theirs\r\nd\r\ne\r\n"
    );
    assert!(
        !text.replace("\r\n", "").contains('\n'),
        "every line ends in CRLF"
    );
}

#[test]
fn a_file_without_a_final_newline_keeps_it_that_way() {
    let base = "a\nb\nc";
    // Clean: ours edits the first line, theirs the unterminated last.
    assert_eq!(merged(base, "A\nb\nc", "a\nb\nC"), ("A\nb\nC".into(), 0));
    // Theirs adds the final newline: a change to the last line like any other.
    assert_eq!(
        merged(base, "A\nb\nc", "a\nb\nc\n"),
        ("A\nb\nc\n".into(), 0)
    );
    // A conflict on the unterminated last line: its markers still sit on lines of their own.
    let (text, conflicts) = merged(base, "a\nb\nours", "a\nb\ntheirs");
    assert_eq!(conflicts, 1);
    assert_eq!(
        text,
        "a\nb\n<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n"
    );
}

#[test]
fn both_sides_adding_the_file_merge_against_an_empty_base() {
    assert_eq!(merged("", "same\n", "same\n"), ("same\n".into(), 0));
    let (text, conflicts) = merged("", "head\nmine\ntail\n", "head\nyours\ntail\n");
    assert_eq!(conflicts, 1);
    assert_eq!(
        text,
        "head\n<<<<<<< ours\nmine\n=======\nyours\n>>>>>>> theirs\ntail\n"
    );
}

#[test]
fn a_side_that_empties_the_file_conflicts_with_an_edit() {
    let (text, conflicts) = merged("a\nb\n", "", "a\nB\n");
    assert_eq!(conflicts, 1);
    assert_eq!(text, "<<<<<<< ours\n=======\na\nB\n>>>>>>> theirs\n");
}

/// A small deterministic generator, so the sweep below needs no dependency.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % below
    }
}

#[test]
fn edits_with_a_line_between_them_always_merge_to_both_edits() {
    let mut rng = Lcg(7);
    for round in 0..500 {
        let n = 4 + rng.next(30);
        let base: Vec<String> = (0..n).map(|i| format!("line {i}\n")).collect();
        // Each line goes to ours (1), theirs (2) or neither (0); a line next to the other
        // side's stays neither, so the two sides' edits never touch.
        let mut owner = vec![0u8; n];
        for i in 0..n {
            let pick = rng.next(4) as u8;
            let near = |side: u8| i > 0 && owner[i - 1] == side;
            owner[i] = match pick {
                1 if !near(2) => 1,
                2 if !near(1) => 2,
                _ => 0,
            };
        }
        let line = |i: usize, side: u8| format!("side {side} {i}\n");
        let edit = |side: u8| -> String {
            (0..n)
                .map(|i| {
                    if owner[i] == side {
                        line(i, side)
                    } else {
                        base[i].clone()
                    }
                })
                .collect()
        };
        let both: String = (0..n)
            .map(|i| match owner[i] {
                0 => base[i].clone(),
                side => line(i, side),
            })
            .collect();
        let base: String = base.concat();
        let m = merge_lines(&base, &edit(1), &edit(2));
        assert_eq!(
            (m.text.as_str(), m.conflicts),
            (both.as_str(), 0),
            "round {round}"
        );
        let swapped = merge_lines(&base, &edit(2), &edit(1));
        assert_eq!(swapped.text, both, "round {round}: the merge is symmetric");
    }
}
