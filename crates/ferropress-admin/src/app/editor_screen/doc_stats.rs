//! The editor's foot line: how long the document is ("486 words · 3 minute read"),
//! counted from the editor's own document as it changes, and from the blocks its
//! layout atoms hold (a layout's cells are text the reader reads too).

use ferropress_core::{Block, BlockKind};
use ferropress_editor_bridge::figures::{FIGURE_KIND_ATTR, FIGURE_KIND_LAYOUT, FIGURE_REF_ATTR};
use rinch::prelude::*;
use rinch_editor_core::Node;
use rinch_web::EditorHandle;

/// Reading speed for the estimate, in words a minute (a common figure for prose
/// read on screen).
const WORDS_PER_MINUTE: usize = 230;

/// The words in `doc`: each textblock's text, counted apart so the last word of
/// one paragraph never runs into the first of the next; a layout atom's are those
/// of the block `figure` finds under its key.
pub(super) fn word_count(doc: &Node, figure: &impl Fn(&str) -> Option<Block>) -> usize {
    if let Some(text) = doc.text() {
        return count_words(text);
    }
    if doc.attrs().get_str(FIGURE_KIND_ATTR) == Some(FIGURE_KIND_LAYOUT) {
        return doc
            .attrs()
            .get_str(FIGURE_REF_ATTR)
            .and_then(figure)
            .map_or(0, |layout| block_words(&layout));
    }
    if doc.is_textblock() {
        // Inline text nodes can split a word (a bold middle), so join them first.
        let mut text = String::new();
        for i in 0..doc.child_count() {
            text.push_str(doc.child(i).text().unwrap_or(" "));
        }
        return count_words(&text);
    }
    (0..doc.child_count())
        .map(|i| word_count(doc.child(i), figure))
        .sum()
}

/// The words in a block and those it holds: the text blocks' runs (joined, as a
/// textblock's are) and code; an image's alt text and caption are not read as prose
/// in the editor's own count either.
fn block_words(block: &Block) -> usize {
    let own = match &block.kind {
        BlockKind::Paragraph { runs, .. }
        | BlockKind::Heading { runs, .. }
        | BlockKind::Quote { runs } => {
            count_words(&runs.iter().map(|r| r.text.as_str()).collect::<String>())
        }
        BlockKind::Code { source, .. } => count_words(source),
        _ => 0,
    };
    own + block.children.iter().map(block_words).sum::<usize>()
}

/// The whitespace-separated words in `text` that carry a letter or digit (a lone
/// dash or bullet isn't a word).
fn count_words(text: &str) -> usize {
    text.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count()
}

/// Whole minutes to read `words`, rounded up; at least one once there is anything.
fn reading_minutes(words: usize) -> usize {
    words.div_ceil(WORDS_PER_MINUTE)
}

/// The foot line's two parts for `words`.
fn stats_text(words: usize) -> (String, String) {
    let count = if words == 1 {
        "1 word".to_owned()
    } else {
        format!("{words} words")
    };
    let read = match reading_minutes(words) {
        0 => String::new(),
        n => format!("{n} minute read"),
    };
    (count, read)
}

/// The foot line under the sheet, recounted whenever `tick` (the view's
/// [`change_tick`](super::super::toolbar::change_tick)) moves. A Memo, so a caret
/// move that leaves the count alone writes nothing to the page.
#[component]
pub(super) fn doc_stats(editor: Signal<EditorHandle>, tick: Signal<u64>) -> NodeHandle {
    let parts = Memo::new(move || {
        tick.get();
        stats_text(word_count(
            &editor.get().doc(),
            &crate::app::figure_store::get,
        ))
    });
    rsx! {
        div { class: "ed__foot", aria-live: "off",
            span { {move || parts.get().0} }
            if !parts.get().1.is_empty() {
                span { {move || parts.get().1} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rinch_editor_core::{Attrs, Fragment, Mark, Schema};

    fn para(schema: &Schema, parts: &[(&str, bool)]) -> Node {
        let bold = schema.mark_type("bold").expect("bold mark").clone();
        let inline = parts
            .iter()
            .map(|(text, strong)| {
                let marks = if *strong {
                    vec![Mark::new(bold.clone(), Attrs::new())]
                } else {
                    vec![]
                };
                schema.text_with_marks(text, marks).expect("text")
            })
            .collect();
        schema
            .branch("paragraph", Fragment::from_children(inline))
            .expect("paragraph")
    }

    #[test]
    fn words_are_counted_per_block_and_across_marks() {
        let schema = Schema::starter_kit();
        let doc = schema
            .branch(
                "doc",
                Fragment::from_children(vec![
                    para(&schema, &[("Static first", false)]),
                    // "wonder" + "ful" in bold is ONE word; the paragraphs stay apart.
                    para(&schema, &[("wonder", false), ("ful pages", true)]),
                ]),
            )
            .expect("doc");
        assert_eq!(word_count(&doc, &|_| None), 4);
    }

    #[test]
    fn a_layouts_cells_count_but_an_images_alt_does_not() {
        let block = |kind: BlockKind, children: Vec<Block>| Block {
            uid: String::new(),
            kind,
            children,
            style: None,
        };
        let text = |t: &str| {
            block(
                BlockKind::Paragraph {
                    runs: vec![ferropress_core::InlineRun {
                        text: t.to_owned(),
                        marks: Vec::new(),
                        href: None,
                        new_window: false,
                        color: None,
                    }],
                    align: None,
                    font_size: None,
                },
                Vec::new(),
            )
        };
        let image = block(
            BlockKind::Image {
                media: "m".into(),
                alt: "an alt text here".into(),
                caption: Vec::new(),
                align: None,
                href: None,
                width: None,
                enlarge: false,
            },
            Vec::new(),
        );
        let layout = block(
            BlockKind::layout(),
            vec![
                block(BlockKind::cell(), vec![text("two words")]),
                block(BlockKind::cell(), vec![text("three more words"), image]),
            ],
        );
        assert_eq!(block_words(&layout), 5);
    }

    #[test]
    fn punctuation_alone_is_not_a_word() {
        assert_eq!(count_words("A list \u{2014} of things \u{2022} here"), 5);
        assert_eq!(count_words("   "), 0);
    }

    #[test]
    fn reading_time_rounds_up() {
        assert_eq!(reading_minutes(0), 0);
        assert_eq!(reading_minutes(1), 1);
        assert_eq!(reading_minutes(230), 1);
        assert_eq!(reading_minutes(231), 2);
    }

    #[test]
    fn the_foot_line_reads_naturally() {
        assert_eq!(stats_text(0), ("0 words".to_owned(), String::new()));
        assert_eq!(
            stats_text(1),
            ("1 word".to_owned(), "1 minute read".to_owned())
        );
        assert_eq!(
            stats_text(486),
            ("486 words".to_owned(), "3 minute read".to_owned())
        );
    }
}
