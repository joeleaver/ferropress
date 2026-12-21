//! The auto-summary: a short plain-text description derived from an entry's body, used where
//! the author wrote no excerpt — the `<meta name="description">` / Open Graph description of a
//! page, and the excerpt line of a listing row (WordPress's auto-excerpt, in characters rather
//! than words).
//!
//! Derived at BUILD time from the block tree (the one source the body itself renders from) and
//! baked into the envelope, so a cache hit never re-parses anything, and the summary changes
//! exactly when the body does — a content edit, which already regenerates the envelope.
//!
//! The two uses have different lengths. The meta description is always cut at
//! [`SUMMARY_MAX_CHARS`]. A listing row's excerpt is cut at the active theme's
//! `[listing] excerpt_chars` ([`EXCERPT_CHARS_DEFAULT`] when it declares none), which is not
//! known when the row is baked: a listing envelope is theme-agnostic, so a theme switch must not
//! need it rebuilt. So a row bakes the head of its plain text, [`summary_head`] (at most
//! [`EXCERPT_CHARS_MAX`] + 1 characters), and the compose step cuts that head to the theme's
//! length ([`listing_excerpt`]), which gives exactly what cutting the whole text would.

use super::*;

/// The longest auto-summary, in characters (before the ellipsis). Sized for a search-result
/// snippet (~155–160 characters) so the derived `<meta name="description">` is not truncated
/// mid-word by the search engine.
pub(crate) const SUMMARY_MAX_CHARS: usize = 155;

/// A listing row's derived excerpt length when the theme declares no `[listing]
/// excerpt_chars`: the meta description's, as before themes could choose.
pub const EXCERPT_CHARS_DEFAULT: usize = SUMMARY_MAX_CHARS;
/// The shortest listing excerpt a theme may declare.
pub const EXCERPT_CHARS_MIN: usize = 20;
/// The longest listing excerpt a theme may declare. It bounds what every listing row bakes
/// ([`summary_head`]), so a listing envelope's size does not depend on its posts' lengths.
pub const EXCERPT_CHARS_MAX: usize = 1000;

/// Collapse `text`'s whitespace runs to single spaces (trimming both ends).
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cut already-collapsed `collapsed` to at most `max_chars` characters at a word boundary,
/// appending `…` when anything was cut. A single word longer than the limit is hard-cut (there
/// is no boundary to cut at).
///
/// Reads only the first `max_chars + 1` characters of `collapsed` and whether there are more,
/// so any prefix of the collapsed text at least that long gives the same result (what
/// [`summary_head`] relies on).
fn cut_collapsed(collapsed: &str, max_chars: usize) -> String {
    // Byte index of the char just past the limit; `None` when the text fits whole.
    let Some((limit, _)) = collapsed.char_indices().nth(max_chars) else {
        return collapsed.to_owned();
    };
    let head = &collapsed[..limit];
    let cut = match head.rfind(' ') {
        Some(space) if space > 0 => &head[..space],
        _ => head,
    };
    let cut = cut.trim_end_matches([',', ';', ':', '.', '-', '—', '–']);
    format!("{cut}…")
}

/// Collapse `text`'s whitespace runs to single spaces and cut it to at most `max_chars`
/// characters at a word boundary, appending `…` when anything was cut. A single word longer
/// than the limit is hard-cut (there is no boundary to cut at). Empty in, empty out.
pub(crate) fn derive_summary(text: &str, max_chars: usize) -> String {
    cut_collapsed(&collapse(text), max_chars)
}

/// The auto-summary of a block tree's plain text (the meta description's).
pub(crate) fn tree_summary(tree: &BlockTree) -> String {
    derive_summary(&tree.plaintext(), SUMMARY_MAX_CHARS)
}

/// What a listing row bakes for its derived excerpt: the block tree's plain text, whitespace
/// collapsed, cut (anywhere, not at a word) to at most [`EXCERPT_CHARS_MAX`] + 1 characters.
/// [`listing_excerpt`] cuts it to the theme's length at compose time.
pub(crate) fn summary_head(tree: &BlockTree) -> String {
    plaintext_head(&tree.plaintext())
}

/// [`summary_head`] of an entry's stored plain text (its `plaintext` field), for the keyword
/// index, which reads entries off change snapshots and never parses a block tree.
pub(crate) fn plaintext_head(text: &str) -> String {
    let collapsed = collapse(text);
    match collapsed.char_indices().nth(EXCERPT_CHARS_MAX + 1) {
        Some((end, _)) => collapsed[..end].to_owned(),
        None => collapsed,
    }
}

/// The excerpt a listing row shows (WordPress's `the_excerpt()` discipline): the author's own
/// excerpt, whole, when it has any text; else the baked [`summary_head`] cut to `chars` at a
/// word boundary. The theme's length applies only to the derived excerpt, as WordPress's
/// `excerpt_length` does. `chars` is clamped to the declarable range, so a value from outside
/// the theme loader can never read past what the head holds.
pub(crate) fn listing_excerpt(own: &str, summary_head: &str, chars: usize) -> String {
    if own.trim().is_empty() {
        cut_collapsed(
            summary_head,
            chars.clamp(EXCERPT_CHARS_MIN, EXCERPT_CHARS_MAX),
        )
    } else {
        own.to_owned()
    }
}

/// The listing excerpt length `theme` declared, else [`EXCERPT_CHARS_DEFAULT`].
pub(crate) fn excerpt_chars_of(theme: &ThemeEngine) -> usize {
    theme
        .listing_excerpt_chars()
        .unwrap_or(EXCERPT_CHARS_DEFAULT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_kept_whole_with_whitespace_collapsed() {
        assert_eq!(derive_summary("  a\n\n b\tc ", 20), "a b c");
        assert_eq!(derive_summary("", 20), "");
    }

    #[test]
    fn long_text_is_cut_at_a_word_boundary_with_an_ellipsis() {
        assert_eq!(derive_summary("one two three four", 9), "one two…");
        // Trailing punctuation before the cut is dropped so it never reads ",…".
        assert_eq!(derive_summary("one, two three", 6), "one…");
    }

    #[test]
    fn a_single_overlong_word_is_hard_cut_on_a_char_boundary() {
        assert_eq!(derive_summary("ééééééé", 3), "ééé…");
    }

    #[test]
    fn exact_limit_is_not_ellipsized() {
        assert_eq!(derive_summary("abc def", 7), "abc def");
    }

    /// Builds a block tree whose plain text is `text` (one paragraph).
    fn tree_of(text: &str) -> BlockTree {
        use ferropress_core::{Block, BlockKind, InlineRun};
        BlockTree::from_blocks(vec![Block {
            uid: "01J0000000000000000000TEST".to_owned(),
            kind: BlockKind::Paragraph {
                runs: vec![InlineRun {
                    text: text.to_owned(),
                    marks: Vec::new(),
                    href: None,
                    new_window: false,
                    color: None,
                }],
                align: None,
                font_size: None,
            },
            children: Vec::new(),
            style: None,
        }])
    }

    #[test]
    fn an_own_excerpt_is_shown_whole_whatever_the_length() {
        let own = "word ".repeat(100);
        assert_eq!(listing_excerpt(&own, "ignored", 20), own);
        // Whitespace-only counts as no excerpt.
        assert_eq!(
            listing_excerpt("  \n ", "one two three", 20),
            "one two three"
        );
    }

    #[test]
    fn the_baked_head_cuts_exactly_like_the_whole_text_at_every_length() {
        // Words of varied lengths, more than the longest declarable excerpt, with whitespace
        // runs to collapse, and a space falling right at the head's end for some lengths.
        let words = [
            "a", "bb", "ccc", "dddd", "eeeee,", "ffffff", "ggggggg.", "é",
        ];
        let text: String = (0..600)
            .map(|i| words[i % words.len()])
            .collect::<Vec<_>>()
            .join(" \n\t ");
        let head = summary_head(&tree_of(&text));
        assert!(head.chars().count() <= EXCERPT_CHARS_MAX + 1);
        for chars in EXCERPT_CHARS_MIN..=EXCERPT_CHARS_MAX {
            assert_eq!(
                listing_excerpt("", &head, chars),
                derive_summary(&text, chars),
                "at {chars} characters",
            );
        }
    }

    #[test]
    fn a_short_body_bakes_whole_and_is_not_ellipsized() {
        let head = summary_head(&tree_of("A short post."));
        assert_eq!(head, "A short post.");
        assert_eq!(listing_excerpt("", &head, 270), "A short post.");
    }

    #[test]
    fn a_length_outside_the_range_is_clamped() {
        let text = "word ".repeat(400);
        let head = summary_head(&tree_of(&text));
        assert_eq!(
            listing_excerpt("", &head, 0),
            derive_summary(&text, EXCERPT_CHARS_MIN)
        );
        assert_eq!(
            listing_excerpt("", &head, usize::MAX),
            derive_summary(&text, EXCERPT_CHARS_MAX),
        );
    }
}
