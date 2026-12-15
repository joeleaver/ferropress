//! Edits the admin's button card makes to a button block a
//! [`Figures`](crate::Figures) store holds: a new button, and each change to its
//! label, link, alignment and new-window flag, checked against the rules
//! `BlockTree::validate` enforces on save, so the card refuses what a save would
//! refuse, at the field the author is typing in.
//!
//! Each edit takes the block as it is held and returns an edited copy (the card
//! holds it under a new key: one undo step), or why the input can't be kept.

use ferropress_core::BUTTON_ALIGNMENTS;
use ferropress_core::block::{Block, BlockKind};

use crate::from_doc::new_block;

/// A new button's label, until the author writes one.
pub const BUTTON_LABEL_DEFAULT: &str = "Button";

/// What a link field says is wrong with an empty or unsafe link.
const LINK_HELP: &str =
    "a web address (https://…), a mailto: address, or a path on this site (/about)";

/// A new button saying [`BUTTON_LABEL_DEFAULT`], with no link yet: the card asks
/// for one, and a save refuses the button until it has one.
pub fn button() -> Block {
    new_block(BlockKind::button(BUTTON_LABEL_DEFAULT, ""), Vec::new())
}

/// The parts of a button block: label, link, alignment, new window.
pub fn button_parts(block: &Block) -> Option<(&str, &str, Option<&str>, bool)> {
    match &block.kind {
        BlockKind::Button {
            label,
            href,
            align,
            new_window,
        } => Some((label, href, align.as_deref(), *new_window)),
        _ => None,
    }
}

/// Why `href` can't be a button's link; `None` when it can.
pub fn link_problem(href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() {
        Some(format!("A button needs a link: {LINK_HELP}."))
    } else if !ferropress_core::is_safe_href(href) {
        Some(format!(
            "{href:?} can't be a button's link; use {LINK_HELP}."
        ))
    } else {
        None
    }
}

fn edit(
    block: &Block,
    f: impl FnOnce(&mut String, &mut String, &mut Option<String>, &mut bool) -> Result<(), String>,
) -> Result<Block, String> {
    let mut block = block.clone();
    let BlockKind::Button {
        label,
        href,
        align,
        new_window,
    } = &mut block.kind
    else {
        return Err("this block isn't a button".to_owned());
    };
    f(label, href, align, new_window)?;
    Ok(block)
}

/// `block` (a button) saying `text`. Spaces at either end are trimmed; a blank
/// label is refused.
pub fn set_button_label(block: &Block, text: &str) -> Result<Block, String> {
    edit(block, |label, _, _, _| {
        let text = text.trim();
        if text.is_empty() {
            return Err("A button needs a label.".to_owned());
        }
        *label = text.to_owned();
        Ok(())
    })
}

/// `block` (a button) going to `text`, trimmed. An empty or unsafe link is refused
/// ([`link_problem`]).
pub fn set_button_href(block: &Block, text: &str) -> Result<Block, String> {
    edit(block, |_, href, _, _| {
        if let Some(why) = link_problem(text) {
            return Err(why);
        }
        *href = text.trim().to_owned();
        Ok(())
    })
}

/// `block` (a button) aligned `choice`, one of [`BUTTON_ALIGNMENTS`]; `None` (or
/// empty) is the theme's default.
pub fn set_button_align(block: &Block, choice: Option<&str>) -> Result<Block, String> {
    edit(block, |_, _, align, _| {
        *align = match choice.filter(|c| !c.is_empty()) {
            None => None,
            Some(c) => Some(
                BUTTON_ALIGNMENTS
                    .iter()
                    .find(|a| **a == c)
                    .map(|a| (*a).to_owned())
                    .ok_or_else(|| format!("{c:?} isn't an alignment a button can have."))?,
            ),
        };
        Ok(())
    })
}

/// `block` (a button) opening its link in a new window, or not.
pub fn set_button_new_window(block: &Block, on: bool) -> Result<Block, String> {
    edit(block, |_, _, _, new_window| {
        *new_window = on;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use ferropress_core::block::BlockTree;

    use super::*;

    fn saves(block: &Block) -> Result<(), String> {
        BlockTree::from_blocks(vec![block.clone()])
            .validate()
            .map_err(|e| e.to_string())
    }

    #[test]
    fn a_new_button_needs_a_link_before_it_saves() {
        let b = button();
        assert_eq!(button_parts(&b), Some(("Button", "", None, false)));
        assert!(saves(&b).unwrap_err().contains("a button needs a link"));
        let b = set_button_href(&b, "  /contact ").unwrap();
        assert_eq!(button_parts(&b), Some(("Button", "/contact", None, false)));
        saves(&b).unwrap();
    }

    #[test]
    fn each_field_is_set_and_checked_as_a_save_would() {
        let b = set_button_href(&button(), "https://example.com/").unwrap();
        let b = set_button_label(&b, "  Book a call ").unwrap();
        let b = set_button_align(&b, Some("center")).unwrap();
        let b = set_button_new_window(&b, true).unwrap();
        assert_eq!(
            button_parts(&b),
            Some(("Book a call", "https://example.com/", Some("center"), true))
        );
        saves(&b).unwrap();
        assert_eq!(
            set_button_label(&b, " ").unwrap_err(),
            "A button needs a label."
        );
        assert!(
            set_button_href(&b, "")
                .unwrap_err()
                .starts_with("A button needs a link")
        );
        assert!(
            set_button_href(&b, "javascript:alert(1)")
                .unwrap_err()
                .contains("can't be a button's link")
        );
        assert!(set_button_align(&b, Some("justify")).is_err());
        let b = set_button_align(&b, Some("")).unwrap();
        assert_eq!(button_parts(&b).unwrap().2, None);
    }

    #[test]
    fn a_button_edit_refuses_another_block() {
        let p = new_block(BlockKind::Separator {}, Vec::new());
        assert!(set_button_label(&p, "x").is_err());
        assert!(button_parts(&p).is_none());
    }
}
