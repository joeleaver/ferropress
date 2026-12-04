//! The read-back check behind [`Rendered::lossless`](super::Rendered).
//!
//! The writer escapes by construction (see [`super::inline`]), and the test
//! suite checks that over many generated trees. This check makes the flag a
//! guarantee rather than a belief: before a write is called lossless, its
//! Markdown is parsed back and compared with the tree, up to uids and the
//! normalization the crate docs describe. Any difference is reported against the
//! first block it touches, so a caller is never told a lossy write is exact.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::marks::{self, Mark};
use crate::parse::markdown_to_tree;

/// `None` when `markdown` reads back as `tree`; otherwise a message for the
/// dropped list naming the first block that differs.
pub(super) fn read_back_difference(tree: &BlockTree, markdown: &str) -> Option<String> {
    let parsed = match markdown_to_tree(markdown) {
        Ok(parsed) => parsed,
        Err(error) => {
            return Some(format!(
                "the written Markdown does not parse back ({error}); edit through the block JSON"
            ));
        }
    };
    let want: Vec<Block> = tree.blocks.iter().map(normalize).collect();
    let got: Vec<Block> = parsed.blocks.iter().map(normalize).collect();
    if got == want {
        return None;
    }
    let index = (0..got.len().max(want.len()))
        .find(|&i| got.get(i) != want.get(i))
        .unwrap_or_default();
    Some(format!(
        "block {}: its Markdown does not read back as the same block; edit it through the \
         block JSON",
        index + 1
    ))
}

/// A block in comparable form: uid blanked, runs and languages normalized.
fn normalize(block: &Block) -> Block {
    let kind = match &block.kind {
        BlockKind::Paragraph { runs } => BlockKind::Paragraph {
            runs: normalize_runs(runs),
        },
        BlockKind::Heading { level, runs } => BlockKind::Heading {
            level: *level,
            runs: normalize_runs(runs),
        },
        BlockKind::Quote { runs } => BlockKind::Quote {
            runs: normalize_runs(runs),
        },
        BlockKind::Code { language, source } => BlockKind::Code {
            language: language.clone().filter(|l| !l.is_empty()),
            source: source.clone(),
        },
        other => other.clone(),
    };
    Block {
        uid: String::new(),
        kind,
        children: block.children.iter().map(normalize).collect(),
    }
}

/// Runs with aliases renamed, marks deduplicated and sorted, empty runs dropped
/// and equal neighbours merged. Only called on trees whose marks all have a
/// Markdown form (anything else was already reported as dropped).
fn normalize_runs(runs: &[InlineRun]) -> Vec<InlineRun> {
    let mut out: Vec<InlineRun> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        let found: Vec<Mark> = run
            .marks
            .iter()
            .filter_map(|m| Mark::from_name(m))
            .collect();
        let marks = marks::names(&found);
        match out.last_mut() {
            Some(last) if last.marks == marks && last.href == run.href => {
                last.text.push_str(&run.text);
            }
            _ => out.push(InlineRun {
                text: run.text.clone(),
                marks,
                href: run.href.clone(),
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

    use super::read_back_difference;

    fn paragraph(text: &str, marks: &[&str]) -> Block {
        Block {
            uid: "any".to_owned(),
            kind: BlockKind::Paragraph {
                runs: vec![InlineRun {
                    text: text.to_owned(),
                    marks: marks.iter().map(|m| (*m).to_owned()).collect(),
                    href: None,
                }],
            },
            children: Vec::new(),
        }
    }

    #[test]
    fn matching_markdown_passes_up_to_uids_and_aliases() {
        let tree = BlockTree::from_blocks(vec![paragraph("a", &["strong", "bold"])]);
        assert_eq!(read_back_difference(&tree, "**a**\n"), None);
    }

    #[test]
    fn a_difference_names_the_first_differing_block() {
        let tree = BlockTree::from_blocks(vec![paragraph("a", &[]), paragraph("b", &[])]);
        let message = read_back_difference(&tree, "a\n\nc\n").expect("differs");
        assert!(message.starts_with("block 2: "), "{message}");
        let message = read_back_difference(&tree, "a\n").expect("differs");
        assert!(message.starts_with("block 2: "), "{message}");
    }

    #[test]
    fn markdown_that_fails_to_parse_is_reported() {
        let tree = BlockTree::from_blocks(vec![paragraph("a", &[])]);
        let message = read_back_difference(&tree, "<div>a</div>\n").expect("differs");
        assert!(message.contains("does not parse back"), "{message}");
    }
}
