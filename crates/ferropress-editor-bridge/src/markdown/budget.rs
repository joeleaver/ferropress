//! How often a mark's attributes are copied: the one way a short body can ask for
//! a huge editor document.
//!
//! The editor document ([`DocNode`](rinch_editor_core::serialize::DocNode)) keeps
//! each mark's attributes on every piece of text the mark covers, and a block
//! tree's run keeps its link target on every run. So a link over many lines, or
//! over many formatting changes, holds its target once per piece: a 1 MiB target
//! over 300 000 line breaks, well inside a 2 MiB body, is 300 GB of copies.
//! rinch's own `Node` shares marks, so reading Markdown is linear up to that
//! point; what is bounded here is what [`to_doc`](rinch_editor_core::Node::to_doc)
//! and the bridge would build from it. Everything else in the conversion is linear
//! in its input.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::{AttrValue, Node};

/// The most bytes of mark attributes a body may hold beyond what its input
/// already spells out. Ordinary links (a target per link, a few formatting
/// changes inside one) stay far under it.
pub const MAX_REPEATED_BYTES: usize = 8 << 20;

/// Bytes of link targets the editor document for `tree` would hold beyond the
/// tree's own copies: each run's target once more for every extra piece of text
/// its line breaks cut it into.
pub(super) fn tree_repeats(tree: &BlockTree) -> usize {
    let mut total = 0usize;
    let mut stack: Vec<&Block> = tree.blocks.iter().collect();
    while let Some(block) = stack.pop() {
        if let Some(runs) = runs_of(&block.kind) {
            total = runs
                .iter()
                .fold(total, |t, r| t.saturating_add(run_repeats(r)));
        }
        stack.extend(&block.children);
    }
    total
}

fn run_repeats(run: &InlineRun) -> usize {
    let Some(href) = &run.href else {
        return 0;
    };
    let pieces = run.text.split('\n').filter(|p| !p.is_empty()).count();
    pieces.saturating_sub(1).saturating_mul(href.len())
}

fn runs_of(kind: &BlockKind) -> Option<&[InlineRun]> {
    match kind {
        BlockKind::Paragraph { runs, .. }
        | BlockKind::Heading { runs, .. }
        | BlockKind::Quote { runs } => Some(runs),
        _ => None,
    }
}

/// Bytes of mark attributes on the text of `doc` (rinch shares them; the editor
/// document and the block tree would hold each one per piece of text).
pub(super) fn node_mark_bytes(doc: &Node) -> usize {
    let mut total = 0usize;
    let mut stack = vec![doc];
    while let Some(node) = stack.pop() {
        for mark in node.marks() {
            for (key, value) in mark.attrs.iter() {
                let value = match value {
                    AttrValue::Str(s) => s.len(),
                    _ => 8,
                };
                total = total.saturating_add(key.len() + value);
            }
        }
        stack.extend(node.content().children());
    }
    total
}
