//! The islands fit a narrow content column (issue #210).
//!
//! A theme on a phone gives its content column 250–330px. The comment form
//! used to be a grid with an implicit column and a `1fr 1fr` row, and a
//! `1fr` (like an implicit `auto` column) has an `auto` minimum: the widest
//! content's min-content width. Two `<input>`s are about 196px each at their
//! intrinsic width, so the form never got narrower than about 400px and the
//! page scrolled sideways.
//!
//! The host tests have no browser to lay a page out in, so these read the
//! sheet for what decides whether an island can shrink: each grid's tracks,
//! each flex row's wrapping, the form controls' own minimum, and how long
//! words break. The PR that fixed #210 also measured the real page at 375px.

use super::ISLAND_CSS;
use super::reader::{declarations, rules, split_top_level};

/// A rule's selectors and its declarations, as `(property, value)`.
type ReadRule = (Vec<String>, Vec<(String, String)>);

/// Every rule of the islands' sheet.
fn sheet() -> Vec<ReadRule> {
    rules(ISLAND_CSS)
        .expect("the island sheet reads")
        .into_iter()
        .map(|(sel, body)| (sel, declarations(&body)))
        .collect()
}

fn value<'a>(decls: &'a [(String, String)], property: &str) -> Option<&'a str> {
    decls
        .iter()
        .rev()
        .find(|(p, _)| p == property)
        .map(|(_, v)| v.as_str())
}

/// `text` with every run of whitespace made one space.
fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether one grid track (as written in `grid-template-columns`) has a
/// minimum that can't exceed the grid's own width: `minmax(0, …)`, or a
/// `minmax(min(100%, …), …)` whose minimum is capped at the grid's width. A
/// `repeat(…)` (a count, `auto-fit` or `auto-fill`) is judged by the track
/// it repeats. Any
/// other track (`1fr`, `auto`, `min-content`, a fixed length) can be wider
/// than a phone's column.
fn track_can_shrink(track: &str) -> bool {
    let track = squash(track);
    if let Some(inner) = track
        .strip_prefix("repeat(")
        .and_then(|t| t.strip_suffix(')'))
    {
        let parts = split_top_level(inner, ',');
        return matches!(parts.as_slice(), [count, repeated]
            if (count == "auto-fit" || count == "auto-fill" || count.parse::<u32>().is_ok())
                && track_can_shrink(repeated));
    }
    let Some(args) = track
        .strip_prefix("minmax(")
        .and_then(|t| t.strip_suffix(')'))
    else {
        return false;
    };
    let parts = split_top_level(args, ',');
    let [min, _max] = parts.as_slice() else {
        return false;
    };
    matches!(min.as_str(), "0" | "0px") || min.replace(' ', "").starts_with("min(100%,")
}

/// No grid in the islands sizes a column to its content: each declares its
/// columns, and every column's minimum is zero or capped at the grid's
/// width. Before #210 the comment form (an implicit column) and its name and
/// email row (`1fr 1fr`) were each at least as wide as two inputs.
#[test]
fn every_grid_column_can_shrink_to_the_content_column() {
    let sheet = sheet();
    let grids: Vec<_> = sheet
        .iter()
        .filter(|(_, d)| matches!(value(d, "display"), Some("grid" | "inline-grid")))
        .collect();
    assert!(grids.len() >= 6, "the reader found the grids: {grids:?}");
    let mut stuck = Vec::new();
    for (selectors, decls) in grids {
        assert!(
            !decls
                .iter()
                .any(|(p, _)| p == "grid-template" || p == "grid"),
            "{selectors:?}: a grid shorthand these tests don't read"
        );
        match value(decls, "grid-template-columns") {
            None => stuck.push(format!("{selectors:?}: implicit column (auto minimum)")),
            Some(columns) => {
                for track in split_top_level(&squash(columns), ' ') {
                    if !track_can_shrink(&track) {
                        stuck.push(format!("{selectors:?}: track `{track}`"));
                    }
                }
            }
        }
    }
    assert!(
        stuck.is_empty(),
        "grid columns with a content-sized minimum: {stuck:?}"
    );
}

/// Whether a flex container's declarations let it wrap, by whichever of
/// `flex-wrap` and `flex-flow` comes last.
fn wraps(decls: &[(String, String)]) -> bool {
    decls
        .iter()
        .rev()
        .find(|(p, _)| p == "flex-wrap" || p == "flex-flow")
        .is_some_and(|(_, v)| {
            v.split_whitespace()
                .any(|w| w == "wrap" || w == "wrap-reverse")
        })
}

/// Every flex row in the islands may wrap (`flex-wrap`, or the `flex-flow`
/// shorthand, naming `wrap` or `wrap-reverse`), so a row of items whose
/// minimum widths add up to more than the column moves its last item down
/// instead of overflowing.
#[test]
fn every_flex_row_wraps() {
    let sheet = sheet();
    let rows: Vec<_> = sheet
        .iter()
        .filter(|(_, d)| matches!(value(d, "display"), Some("flex" | "inline-flex")))
        .collect();
    assert!(rows.len() >= 2, "the reader found the flex rows: {rows:?}");
    let unwrapped: Vec<_> = rows
        .iter()
        .filter(|(_, d)| !wraps(d))
        .map(|(s, _)| s)
        .collect();
    assert!(
        unwrapped.is_empty(),
        "flex rows that never wrap: {unwrapped:?}"
    );
}

/// The text inputs and the textarea fill their column, padding and border
/// included, and may shrink below their intrinsic width (an `<input>`'s is
/// about 20 characters wide), which is also what lets the search box share
/// its row with the button.
#[test]
fn form_controls_fill_their_column_and_can_shrink() {
    let sheet = sheet();
    for control in [".fp-input", ".fp-textarea"] {
        let decls: Vec<_> = sheet
            .iter()
            .filter(|(sel, _)| sel.iter().any(|s| s == control))
            .flat_map(|(_, d)| d.iter().cloned())
            .collect();
        for (property, expected) in [
            ("width", "100%"),
            ("min-width", "0"),
            ("box-sizing", "border-box"),
        ] {
            assert_eq!(
                value(&decls, property),
                Some(expected),
                "{control} {property}"
            );
        }
    }
}

/// Long words and links (a pasted URL in a comment, a long author name)
/// break rather than widen the island: `overflow-wrap: anywhere` on the
/// island root, which every island element inherits, and which also lowers
/// their min-content width (`break-word` would not).
#[test]
fn long_words_break_anywhere_in_the_island() {
    let sheet = sheet();
    let root = sheet
        .iter()
        .find(|(sel, _)| sel == &[".fp-island"])
        .expect("the .fp-island rule");
    assert_eq!(value(&root.1, "overflow-wrap"), Some("anywhere"));
    let overridden: Vec<_> = sheet
        .iter()
        .filter(|(sel, d)| sel != &[".fp-island"] && value(d, "overflow-wrap").is_some())
        .map(|(s, _)| s)
        .collect();
    assert!(
        overridden.is_empty(),
        "rules that undo the island's word breaking: {overridden:?}"
    );
}

#[test]
fn reads_grid_tracks() {
    for ok in [
        "minmax(0, 1fr)",
        "minmax(0px,2fr)",
        "repeat(auto-fit, minmax(min(100%, 12rem), 1fr))",
        "repeat(auto-fill,minmax(min(100%,10em),1fr))",
        "repeat(2, minmax(0, 1fr))",
    ] {
        assert!(track_can_shrink(ok), "{ok}");
    }
    for stuck in [
        "1fr",
        "auto",
        "min-content",
        "200px",
        "minmax(12rem, 1fr)",
        "minmax(auto, 1fr)",
        "repeat(auto-fit, minmax(12rem, 1fr))",
    ] {
        assert!(!track_can_shrink(stuck), "{stuck}");
    }
}
