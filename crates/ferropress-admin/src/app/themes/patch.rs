//! Unified diffs, as the server's `diff` route writes them (git style: `---`/`+++`
//! headers, `@@` hunks, `\ No newline at end of file`). Parsed into numbered
//! lines for the diff views, counted for the `+N −M` deltas, and written here
//! ([`unified`]) where the screen has both texts, as the conflicts screen does to
//! say which lines each side changed. Pure, so tested here.

use similar::{ChangeTag, TextDiff};

/// What one displayed diff line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    /// A hunk header (`@@ -a,b +c,d @@ …`).
    Hunk,
    Context,
    Add,
    Del,
}

/// One displayed diff line, with its number on each side it exists on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffLine {
    pub(crate) kind: LineKind,
    pub(crate) old: Option<usize>,
    pub(crate) new: Option<usize>,
    /// The line's text without its marker or line ending (the whole header for a
    /// hunk).
    pub(crate) text: String,
}

/// A hunk header's two starts: `@@ -old[,n] +new[,n] @@`.
fn hunk_starts(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let start = |s: &str| s.split(',').next()?.parse::<usize>().ok();
    Some((start(old)?, start(new)?))
}

/// The lines of `patch` to display, numbered. Everything before the first hunk
/// (the `diff --git`, `---` and `+++` headers) is left out, and so are the `\ No
/// newline` notes.
pub(crate) fn parse(patch: &str) -> Vec<DiffLine> {
    let mut out = Vec::new();
    let (mut old, mut new) = (0usize, 0usize);
    let mut in_hunk = false;
    for line in patch.lines() {
        if let Some((o, n)) = hunk_starts(line) {
            in_hunk = true;
            (old, new) = (o, n);
            out.push(DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: line.to_owned(),
            });
            continue;
        }
        if !in_hunk || line.starts_with('\\') {
            continue;
        }
        let (kind, text) = match line.as_bytes().first() {
            Some(b'+') => (LineKind::Add, &line[1..]),
            Some(b'-') => (LineKind::Del, &line[1..]),
            Some(b' ') => (LineKind::Context, &line[1..]),
            // An empty context line some writers emit without its space.
            None => (LineKind::Context, ""),
            // A new file section (`diff --git …`) ends the hunk.
            _ => {
                in_hunk = false;
                continue;
            }
        };
        let (o, n) = match kind {
            LineKind::Add => (None, Some(new)),
            LineKind::Del => (Some(old), None),
            _ => (Some(old), Some(new)),
        };
        if o.is_some() {
            old += 1;
        }
        if n.is_some() {
            new += 1;
        }
        out.push(DiffLine {
            kind,
            old: o,
            new: n,
            text: text.to_owned(),
        });
    }
    out
}

/// How many lines `patch` adds and removes.
pub(crate) fn counts(patch: &str) -> (usize, usize) {
    parse(patch)
        .iter()
        .fold((0, 0), |(add, del), line| match line.kind {
            LineKind::Add => (add + 1, del),
            LineKind::Del => (add, del + 1),
            _ => (add, del),
        })
}

/// The hunks of a unified diff from `old` to `new` with three lines of context,
/// in the same form the server writes (so [`parse`] reads both). Empty when the
/// texts are equal.
pub(crate) fn unified(old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let diff = TextDiff::configure().diff_slices(&old_lines, &new_lines);
    let mut out = String::new();
    for group in diff.grouped_ops(3) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old_range = first.old_range().start..last.old_range().end;
        let new_range = first.new_range().start..last.new_range().end;
        out.push_str(&format!(
            "@@ -{} +{} @@\n",
            hunk_range(old_range.start, old_range.len()),
            hunk_range(new_range.start, new_range.len())
        ));
        for op in &group {
            for change in diff.iter_changes(op) {
                out.push(match change.tag() {
                    ChangeTag::Equal => ' ',
                    ChangeTag::Delete => '-',
                    ChangeTag::Insert => '+',
                });
                let line = change.value();
                out.push_str(line);
                if !line.ends_with('\n') {
                    out.push_str("\n\\ No newline at end of file\n");
                }
            }
        }
    }
    out
}

/// One side of a hunk header, as git writes it.
fn hunk_range(start: usize, len: usize) -> String {
    match len {
        0 => format!("{start},0"),
        1 => format!("{}", start + 1),
        _ => format!("{},{len}", start + 1),
    }
}

/// The `+N −M` of a patch, as the screens print it (`−` is U+2212).
pub(crate) fn delta_text(patch: &str) -> (String, String) {
    let (add, del) = counts(patch);
    (format!("+{add}"), format!("\u{2212}{del}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server-style patch. Written with `concat!` so each line's leading
    /// space (a context marker) survives.
    const PATCH: &str = concat!(
        "diff --git a/site.css b/site.css\n",
        "--- a/site.css\n",
        "+++ b/site.css\n",
        "@@ -1,4 +1,5 @@\n",
        " a {\n",
        "-  color: red;\n",
        "+  color: blue;\n",
        "+  margin: 0;\n",
        " }\n",
        " \n",
    );

    #[test]
    fn parse_numbers_each_side() {
        let lines = parse(PATCH);
        let shape: Vec<(LineKind, Option<usize>, Option<usize>, &str)> = lines
            .iter()
            .map(|l| (l.kind, l.old, l.new, l.text.as_str()))
            .collect();
        assert_eq!(
            shape,
            vec![
                (LineKind::Hunk, None, None, "@@ -1,4 +1,5 @@"),
                (LineKind::Context, Some(1), Some(1), "a {"),
                (LineKind::Del, Some(2), None, "  color: red;"),
                (LineKind::Add, None, Some(2), "  color: blue;"),
                (LineKind::Add, None, Some(3), "  margin: 0;"),
                (LineKind::Context, Some(3), Some(4), "}"),
                (LineKind::Context, Some(4), Some(5), ""),
            ]
        );
        assert_eq!(counts(PATCH), (2, 1));
        assert_eq!(delta_text(PATCH), ("+2".to_owned(), "\u{2212}1".to_owned()));
    }

    #[test]
    fn a_second_file_section_ends_the_first_files_hunk() {
        let two = format!("{PATCH}diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-x\n+y\n");
        let lines = parse(&two);
        assert_eq!(lines.iter().filter(|l| l.kind == LineKind::Hunk).count(), 2);
        assert_eq!(counts(&two), (3, 2));
    }

    #[test]
    fn unified_numbers_each_line_where_it_sits_in_its_file() {
        let cases = [
            ("a\nb\nc\n", "a\nB\nc\n"),
            ("", "new file\n"),
            ("gone\n", ""),
            (
                "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n",
                "one\ntwo\n3\nfour\nfive\nsix\nseven\neight\nnine\n10\neleven\n",
            ),
            ("no newline", "no newline\nnow two"),
            ("x\ny\n", "x\n"),
            ("1\n2\n3\n4\n5\n6\n7\n8\n9\n", "1\n2\n3\n4\n6\n7\n8\n9\n"),
        ];
        for (old, new) in cases {
            let patch = unified(old, new);
            let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
                (old.lines().collect(), new.lines().collect());
            let lines = parse(&patch);
            assert!(lines.iter().any(|l| l.kind != LineKind::Hunk), "{patch}");
            for line in lines {
                if let Some(n) = line.old {
                    assert_eq!(old_lines[n - 1], line.text, "{old:?} -> {new:?}\n{patch}");
                }
                if let Some(n) = line.new {
                    assert_eq!(new_lines[n - 1], line.text, "{old:?} -> {new:?}\n{patch}");
                }
            }
        }
        assert_eq!(unified("same\n", "same\n"), "");
    }
}
