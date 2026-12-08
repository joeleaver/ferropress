use super::*;

fn kinds(merged: &str, ours: &str) -> Vec<(usize, Kind)> {
    lines(merged, ours)
        .iter()
        .map(|l| (l.num, l.kind))
        .collect()
}

#[test]
fn a_clash_sets_its_markers_and_each_sides_lines() {
    let ours = "a\nours\nz\n";
    let merged = "a\n<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\nz\n";
    assert_eq!(
        kinds(merged, ours),
        [
            (1, Kind::Plain),
            (2, Kind::Marker),
            (3, Kind::Ours),
            (4, Kind::Marker),
            (5, Kind::Theirs),
            (6, Kind::Marker),
            (7, Kind::Plain),
        ]
    );
    assert_eq!(lines(merged, ours)[2].text, "ours");
}

#[test]
fn a_clean_merge_marks_the_lines_it_brought_in() {
    let ours = "top\na\nb\n";
    let merged = "top\na\nb\nadded\n";
    assert_eq!(
        kinds(merged, ours),
        [
            (1, Kind::Plain),
            (2, Kind::Plain),
            (3, Kind::Plain),
            (4, Kind::Brought)
        ]
    );
}

#[test]
fn crlf_lines_compare_and_show_without_their_endings() {
    let ours = "a\r\nb\r\n";
    let merged = "a\r\n<<<<<<< ours\r\nb\r\n=======\r\nc\r\n>>>>>>> theirs\r\n";
    let shown = lines(merged, ours);
    assert_eq!(shown[0].kind, Kind::Plain);
    assert_eq!(shown[1].kind, Kind::Marker);
    assert_eq!(shown[1].text, OURS_MARKER);
    assert_eq!(shown[4].text, "c");
}

#[test]
fn a_separator_outside_a_clash_is_an_ordinary_line() {
    let ours = "Title\n=======\n";
    let merged = "Title\n=======\nnew\n";
    assert_eq!(
        kinds(merged, ours),
        [(1, Kind::Plain), (2, Kind::Plain), (3, Kind::Brought)]
    );
}

#[test]
fn long_runs_as_ours_has_them_fold() {
    let ours: String = (1..=20).map(|n| format!("{n}\n")).collect();
    let merged = format!("{ours}new\n");
    let shown: Vec<String> = pieces(&merged, &ours)
        .iter()
        .map(|p| match p {
            Piece::Row(l) => l.num.to_string(),
            Piece::Fold(ls) => format!("fold{}", ls.len()),
        })
        .collect();
    assert_eq!(shown, ["fold17", "18", "19", "20", "21"]);
}

#[test]
fn the_markers_left_are_found_by_line() {
    let ours = "a\n";
    let theirs = "b\n";
    let text = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
    assert_eq!(markers_left(text, ours, theirs), [1, 3, 5]);
    // The person kept both lines and deleted the markers.
    assert_eq!(markers_left("a\nb\n", ours, theirs), Vec::<usize>::new());
    // A separator a side has of its own doesn't hold the save.
    let ours = "Title\n=======\n";
    assert_eq!(
        markers_left("Title\n=======\nmore\n", ours, theirs),
        Vec::<usize>::new()
    );
    assert_eq!(
        markers_left("Title\n=======\n=======\n", ours, theirs),
        [2, 3]
    );
    // An opening marker with no newline after it still counts.
    assert_eq!(markers_left("x\n<<<<<<< ours", "x\n", theirs), [2]);
}

#[test]
fn a_lines_start_is_counted_in_utf16_units() {
    let text = "\u{1F600}\nab\r\nc";
    assert_eq!(line_start(text, 1), 0);
    assert_eq!(line_start(text, 2), 3);
    assert_eq!(line_start(text, 3), 7);
    assert_eq!(conflicts_left_text(2), "2 conflicts to settle by hand.");
}

#[test]
fn an_edited_merge_keeps_the_files_crlf_endings() {
    assert_eq!(with_line_endings("a\nb\n", "x\r\ny\r\n"), "a\r\nb\r\n");
    assert_eq!(with_line_endings("a\r\nb", "x\r\n"), "a\r\nb");
    assert_eq!(with_line_endings("a\nb\n", "x\ny\n"), "a\nb\n");
}
