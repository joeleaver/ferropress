//! The auto-summary: a short plain-text description derived from an entry's body, used where
//! the author wrote no excerpt — the `<meta name="description">` / Open Graph description of a
//! page, and the excerpt line of a listing row (WordPress's auto-excerpt, in characters rather
//! than words so it fits a search-result snippet).
//!
//! Derived at BUILD time from the block tree (the one source the body itself renders from) and
//! baked into the envelope, so a cache hit never re-parses anything, and the summary changes
//! exactly when the body does — a content edit, which already regenerates the envelope.

use super::*;

/// The longest auto-summary, in characters (before the ellipsis). Sized for a search-result
/// snippet (~155–160 characters) so the derived `<meta name="description">` is not truncated
/// mid-word by the search engine.
pub(crate) const SUMMARY_MAX_CHARS: usize = 155;

/// Collapse `text`'s whitespace runs to single spaces and cut it to at most `max_chars`
/// characters at a word boundary, appending `…` when anything was cut. A single word longer
/// than the limit is hard-cut (there is no boundary to cut at). Empty in, empty out.
pub(crate) fn derive_summary(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    // Byte index of the char just past the limit; cut at the last space before it.
    let limit = collapsed
        .char_indices()
        .nth(max_chars)
        .map_or(collapsed.len(), |(i, _)| i);
    let head = &collapsed[..limit];
    let cut = match head.rfind(' ') {
        Some(space) if space > 0 => &head[..space],
        _ => head,
    };
    let cut = cut.trim_end_matches([',', ';', ':', '.', '-', '—', '–']);
    format!("{cut}…")
}

/// The auto-summary of a block tree's plain text.
pub(crate) fn tree_summary(tree: &BlockTree) -> String {
    derive_summary(&tree.plaintext(), SUMMARY_MAX_CHARS)
}

/// The auto-summary of a stored content object, from its `block_tree`. A missing or unparseable
/// tree yields an empty summary (the listing row simply shows no excerpt) — never a failure: a
/// row's summary must not take down the whole listing.
pub(crate) fn object_summary(obj: &Object) -> String {
    match obj.get("block_tree") {
        Some(Value::Json(json)) => match BlockTree::from_json_value(json.clone()) {
            Ok(tree) => tree_summary(&tree),
            Err(e) => {
                tracing::warn!(
                    error = %e, object_id = obj.id.0,
                    "could not parse a block tree for its summary; showing none",
                );
                String::new()
            }
        },
        _ => String::new(),
    }
}

/// The author's excerpt when it has any text, else the auto-summary — the "excerpt" a listing
/// row shows (WordPress's `the_excerpt()` discipline).
pub(crate) fn excerpt_or_summary(excerpt: String, summary: impl FnOnce() -> String) -> String {
    if excerpt.trim().is_empty() {
        summary()
    } else {
        excerpt
    }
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
}
