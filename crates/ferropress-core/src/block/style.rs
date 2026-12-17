//! Block styles: the named looks a theme declares (`[block_styles]` in `theme.toml`)
//! and a block wears by name, as [`Block::style`](super::Block::style). Content
//! names a style; the theme's CSS draws it (`docs/design/block-styles.md`).
//!
//! Core knows only the grammar of a name and which kinds of block take a style.
//! Whether the active theme declares a name is the theme's business, so a block
//! tree stays valid under every theme.

/// The kinds of block that take a style: the containers page builders dress as
/// cards, and the blocks WordPress's own block styles cover.
pub const STYLED_KINDS: [&str; 5] = ["layout", "cell", "image", "gallery", "button"];

/// The longest a style name may be, in bytes.
pub const STYLE_NAME_MAX: usize = 40;

/// Whether `name` is a style name: lowercase ASCII letters and digits in runs joined
/// by single hyphens (`card`, `soft-card`, `v2`), at most [`STYLE_NAME_MAX`] bytes.
/// The same grammar as a page template's name, so a name is also safe as part of a
/// class (`fp-style-<name>`).
pub fn is_style_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= STYLE_NAME_MAX
        && name.split('-').all(|run| {
            !run.is_empty()
                && run
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Whether `name` is a font size's name (`medium`, `x-large`, `2xl`): the grammar of a
/// [style name](is_style_name), so it too is safe as part of a class
/// (`fp-size-<name>`).
pub fn is_font_size_name(name: &str) -> bool {
    is_style_name(name)
}

/// Whether a block of kind `type_name` ([`BlockKind::type_name`](super::BlockKind::type_name))
/// takes a style.
pub fn takes_style(type_name: &str) -> bool {
    STYLED_KINDS.contains(&type_name)
}

#[cfg(test)]
mod tests {
    use super::super::{Block, BlockKind, BlockTree};
    use super::*;

    #[test]
    fn a_style_name_is_hyphenated_lowercase_runs() {
        for good in ["card", "soft-card", "v2", "a-1-b", &"x".repeat(40)] {
            assert!(is_style_name(good), "{good}");
        }
        for bad in [
            "",
            "Card",
            "soft_card",
            "-card",
            "card-",
            "soft--card",
            "card ",
            "fp\"x",
            "kärt",
            &"x".repeat(41),
        ] {
            assert!(!is_style_name(bad), "{bad:?}");
        }
    }

    fn layout() -> BlockKind {
        BlockKind::Layout {
            gap: None,
            row_gap: None,
            justify: None,
            align: None,
            wrap: false,
            stack: None,
            width: None,
        }
    }

    fn tree(kind: BlockKind, style: &str) -> BlockTree {
        let children = match kind {
            BlockKind::Layout { .. } => ["c1", "c2"]
                .map(|uid| Block {
                    uid: uid.to_owned(),
                    kind: BlockKind::cell(),
                    style: Some(style.to_owned()),
                    children: Vec::new(),
                })
                .to_vec(),
            _ => Vec::new(),
        };
        BlockTree::from_blocks(vec![Block {
            uid: "b".to_owned(),
            kind,
            style: Some(style.to_owned()),
            children,
        }])
    }

    #[test]
    fn a_block_of_a_kind_that_takes_one_saves_a_style() {
        tree(layout(), "card").validate().unwrap();
        let err = tree(layout(), "Card").validate().unwrap_err();
        assert!(
            err.to_string()
                .contains("blocks[0] (layout): style \"Card\" is not a style name"),
            "{err}"
        );
        // A cell's style is checked too (a layout checks its cells itself).
        let mut t = tree(layout(), "card");
        t.blocks[0].children[1].style = Some("a b".to_owned());
        let err = t.validate().unwrap_err();
        assert!(
            err.to_string()
                .contains("blocks[0].children[1] (cell): style"),
            "{err}"
        );
    }

    #[test]
    fn a_block_of_another_kind_refuses_a_style() {
        let err = tree(BlockKind::Separator {}, "card")
            .validate()
            .unwrap_err();
        assert!(
            err.to_string().contains(
                "blocks[0] (separator): a separator takes no style; only layout, cell, image, gallery, button blocks do"
            ),
            "{err}"
        );
    }

    #[test]
    fn only_the_listed_kinds_take_a_style() {
        for kind in STYLED_KINDS {
            assert!(takes_style(kind));
        }
        for kind in [
            "paragraph",
            "heading",
            "quote",
            "custom",
            "form_field",
            "spacer",
        ] {
            assert!(!takes_style(kind), "{kind}");
        }
    }
}
