//! The block style a card picks for its block (`docs/design/block-styles.md`): one of
//! the active theme's styles by name, or none. The edit checks what
//! `BlockTree::validate` checks on save (a kind that takes a style, a well-formed
//! name), so the card refuses what a save would refuse. Whether the active theme
//! declares the name is the menu's business, not the block's: a block keeps a style
//! the theme no longer declares, and renders without it until a theme that has it is
//! active again.

use ferropress_core::block::Block;
use ferropress_core::{STYLED_KINDS, is_style_name, takes_style};

/// `block` wearing `style` (`None` or empty: no style); `Err` says why it can't.
pub fn set_style(block: &Block, style: Option<&str>) -> Result<Block, String> {
    let mut block = block.clone();
    block.style = checked_style(block.kind.type_name(), style)?;
    Ok(block)
}

/// `style` for a block of kind `type_name`, as kept (`None` for none), or why not.
pub fn checked_style(type_name: &str, style: Option<&str>) -> Result<Option<String>, String> {
    let Some(name) = style.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !takes_style(type_name) {
        return Err(format!(
            "A {type_name} block takes no style; only {} blocks do.",
            STYLED_KINDS.join(", ")
        ));
    }
    if !is_style_name(name) {
        return Err(format!(
            "{name:?} isn't a style name: lowercase letters and digits joined by single hyphens."
        ));
    }
    Ok(Some(name.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_core::block::BlockKind;

    fn button() -> Block {
        crate::button_edit::button()
    }

    #[test]
    fn a_style_is_set_and_cleared() {
        let styled = set_style(&button(), Some("outline")).unwrap();
        assert_eq!(styled.style.as_deref(), Some("outline"));
        assert_eq!(set_style(&styled, None).unwrap().style, None);
        assert_eq!(set_style(&styled, Some("  ")).unwrap().style, None);
        // Nothing else about the block changes.
        assert_eq!(set_style(&styled, None).unwrap().kind, button().kind);
    }

    #[test]
    fn what_a_save_refuses_is_refused() {
        let err = set_style(&button(), Some("Outline")).unwrap_err();
        assert!(err.contains("isn't a style name"), "{err}");
        let spacer = crate::from_doc::new_block(
            BlockKind::Spacer {
                height: "2rem".to_owned(),
            },
            Vec::new(),
        );
        let err = set_style(&spacer, Some("card")).unwrap_err();
        assert!(err.starts_with("A spacer block takes no style"), "{err}");
        // Clearing is always allowed.
        assert!(set_style(&spacer, None).is_ok());
    }
}
