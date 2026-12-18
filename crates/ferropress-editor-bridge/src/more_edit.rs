//! Edits the admin's read-more card makes to a break a [`Figures`](crate::Figures) store
//! holds: a new break, and its link text, checked against the rule
//! `BlockTree::validate` enforces on save ([`ferropress_core::is_more_text`]), so the
//! card refuses what a save would refuse, at the field the author is typing in. And
//! whether an editor document already has its one break, so the "+" menu offers no
//! second.

use ferropress_core::block::{Block, BlockKind};
use ferropress_core::{MORE_TEXT_MAX, is_more_text};
use rinch_editor_core::Fragment;

use crate::figures::{FIGURE_KIND_ATTR, FIGURE_KIND_MORE};
use crate::from_doc::new_block;

/// A new break whose link text the theme chooses.
pub fn more() -> Block {
    new_block(BlockKind::more(), Vec::new())
}

/// A break's link text: `Some("")` for one whose words the theme chooses, `None` for a
/// block that isn't a break.
pub fn more_text(block: &Block) -> Option<&str> {
    match &block.kind {
        BlockKind::More { text } => Some(text.as_deref().unwrap_or("")),
        _ => None,
    }
}

/// `block` (a break) with `text` as its link text. Spaces at either end are trimmed;
/// blank leaves the words to the theme. Text a save would refuse is refused here, saying
/// why.
pub fn set_more_text(block: &Block, text: &str) -> Result<Block, String> {
    let mut block = block.clone();
    let BlockKind::More { text: words } = &mut block.kind else {
        return Err("this block isn't a read-more break".to_owned());
    };
    let text = text.trim();
    if text.is_empty() {
        *words = None;
    } else if is_more_text(text) {
        *words = Some(text.to_owned());
    } else if text.chars().count() > MORE_TEXT_MAX {
        return Err(format!(
            "The link text is at most {MORE_TEXT_MAX} characters."
        ));
    } else {
        return Err("The link text is plain words on one line, without \"-->\".".to_owned());
    }
    Ok(block)
}

/// Whether a document's top-level `content` already holds a read-more break (a figure
/// atom of kind [`FIGURE_KIND_MORE`]): a body has one at most.
pub fn holds_more(content: &Fragment) -> bool {
    content.children().iter().any(|node| {
        node.type_name() == "embed"
            && node.attrs().get_str(FIGURE_KIND_ATTR) == Some(FIGURE_KIND_MORE)
    })
}
