//! **Plain text in**: a body typed into a plain `<textarea>` (the admin's Quick
//! draft) as a block tree. A blank line starts a new paragraph and a single line
//! break stays a line break inside its paragraph (a `\n` in the run, which the
//! editor shows as a `hard_break`), so the draft opens in the editor as it was typed.
//! Nothing in the text is read as markup.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use uuid::Uuid;

/// The block tree of `text`: one paragraph per run of non-blank lines, each line's
/// trailing spaces dropped. Text with no visible characters is an empty tree.
pub fn plain_text_to_block_tree(text: &str) -> BlockTree {
    let mut blocks = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines().chain(std::iter::once("")) {
        let line = line.trim_end();
        if line.trim().is_empty() {
            if !lines.is_empty() {
                blocks.push(paragraph(lines.join("\n")));
                lines.clear();
            }
        } else {
            lines.push(line);
        }
    }
    BlockTree::from_blocks(blocks)
}

fn paragraph(text: String) -> Block {
    Block {
        uid: Uuid::new_v4().to_string(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text,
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(tree: &BlockTree) -> Vec<String> {
        tree.blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Paragraph { runs, .. } => runs.iter().map(|r| r.text.as_str()).collect(),
                other => panic!("not a paragraph: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn blank_lines_separate_paragraphs_and_line_breaks_stay() {
        let tree = plain_text_to_block_tree("First line\nsecond line\n\n\n  Next  \r\nend \n");
        assert_eq!(texts(&tree), ["First line\nsecond line", "  Next\nend"]);
    }

    #[test]
    fn markup_is_kept_as_text() {
        let tree = plain_text_to_block_tree("# not a heading *or bold*");
        assert_eq!(texts(&tree), ["# not a heading *or bold*"]);
    }

    #[test]
    fn whitespace_only_text_is_an_empty_tree() {
        assert!(plain_text_to_block_tree(" \n\t\n").blocks.is_empty());
    }

    #[test]
    fn every_paragraph_gets_its_own_uid() {
        let tree = plain_text_to_block_tree("a\n\nb");
        assert_ne!(tree.blocks[0].uid, tree.blocks[1].uid);
    }
}
