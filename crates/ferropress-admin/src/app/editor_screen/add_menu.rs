//! What the block handle's "+" menu adds below a block: the text blocks (made by
//! an editor command on the empty paragraph opened for them), the figures a
//! picker fills (an image, a gallery), a separator, a spacer, a button, the read-more
//! break (once, in the post's own document), and a layout in one
//! of the [`Preset`] shapes, each drawn in the menu as its row of cells.

use ferropress_core::LAYOUT_DEPTH_MAX;
use ferropress_core::block::Block;
use ferropress_editor_bridge::button_edit::button;
use ferropress_editor_bridge::layout_edit::{Preset, layout_of, spacer};
use ferropress_editor_bridge::more_edit::more;

/// A kind of block the "+" menu adds below a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AddChoice {
    Paragraph,
    Heading2,
    Heading3,
    BulletList,
    NumberedList,
    Quote,
    CodeBlock,
    Image,
    Gallery,
    Separator,
    Spacer,
    Button,
    More,
    Layout(Preset),
}

impl AddChoice {
    /// The menu's blocks, in order; the layouts follow under their own heading.
    pub(super) const BLOCKS: [AddChoice; 13] = [
        AddChoice::Paragraph,
        AddChoice::Heading2,
        AddChoice::Heading3,
        AddChoice::BulletList,
        AddChoice::NumberedList,
        AddChoice::Quote,
        AddChoice::CodeBlock,
        AddChoice::Image,
        AddChoice::Gallery,
        AddChoice::Separator,
        AddChoice::Spacer,
        AddChoice::Button,
        AddChoice::More,
    ];

    /// The menu's layouts, one per preset.
    pub(super) fn layouts() -> Vec<AddChoice> {
        Preset::ALL.into_iter().map(AddChoice::Layout).collect()
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            AddChoice::Paragraph => "Paragraph",
            AddChoice::Heading2 => "Heading 2",
            AddChoice::Heading3 => "Heading 3",
            AddChoice::BulletList => "Bulleted list",
            AddChoice::NumberedList => "Numbered list",
            AddChoice::Quote => "Quote",
            AddChoice::CodeBlock => "Code block",
            AddChoice::Image => "Image",
            AddChoice::Gallery => "Gallery",
            AddChoice::Separator => "Separator",
            AddChoice::Spacer => "Spacer",
            AddChoice::Button => "Button",
            AddChoice::More => "Read more",
            AddChoice::Layout(preset) => preset.label(),
        }
    }

    /// The editor command that turns the empty paragraph opened below into this
    /// kind of block; `None` for a paragraph (it already is one), the figures a
    /// picker fills, and the figures put there whole ([`AddChoice::figure`]).
    pub(super) fn command(self) -> Option<&'static str> {
        match self {
            AddChoice::Paragraph
            | AddChoice::Image
            | AddChoice::Gallery
            | AddChoice::Spacer
            | AddChoice::Button
            | AddChoice::More
            | AddChoice::Layout(_) => None,
            AddChoice::Separator => Some("insertHorizontalRule"),
            AddChoice::Heading2 => Some("setHeading2"),
            AddChoice::Heading3 => Some("setHeading3"),
            AddChoice::BulletList => Some("toggleBulletList"),
            AddChoice::NumberedList => Some("toggleOrderedList"),
            AddChoice::Quote => Some("wrapInBlockquote"),
            AddChoice::CodeBlock => Some("setCodeBlock"),
        }
    }

    /// The figure that takes the empty paragraph's place, made at once (no
    /// picker): a spacer, a button (which asks for its link), the read-more break, or a
    /// layout of empty cells.
    pub(super) fn figure(self) -> Option<Block> {
        match self {
            AddChoice::Spacer => Some(spacer()),
            AddChoice::Button => Some(button()),
            AddChoice::More => Some(more()),
            AddChoice::Layout(preset) => Some(layout_of(preset)),
            _ => None,
        }
    }

    /// Whether it can go in an editor `depth` layouts deep (0: the document
    /// itself): a layout only where it would not nest past `LAYOUT_DEPTH_MAX`, the
    /// read-more break only in the document itself, between its top-level blocks (the
    /// menu also offers no second one: `more_edit::holds_more`).
    pub(super) fn fits_at(self, depth: usize) -> bool {
        match self {
            AddChoice::Layout(_) => depth < LAYOUT_DEPTH_MAX,
            AddChoice::More => depth == 0,
            _ => true,
        }
    }
}

/// A preset's cells as the menu draws them: each one's flex grow, from its size
/// (`None`: an equal share, `Nfr`: N).
pub(super) fn preset_shares(preset: Preset) -> Vec<String> {
    preset
        .sizes()
        .iter()
        .map(|size| {
            size.and_then(|s| s.strip_suffix("fr"))
                .unwrap_or("1")
                .to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rinch_editor_core::EditorState;

    #[test]
    fn each_add_choice_has_its_command() {
        let commands: Vec<_> = AddChoice::BLOCKS.iter().map(|c| c.command()).collect();
        assert_eq!(
            commands,
            [
                None,
                Some("setHeading2"),
                Some("setHeading3"),
                Some("toggleBulletList"),
                Some("toggleOrderedList"),
                Some("wrapInBlockquote"),
                Some("setCodeBlock"),
                None,
                None,
                Some("insertHorizontalRule"),
                None,
                None,
                None,
            ]
        );
        assert!(AddChoice::layouts().iter().all(|c| c.command().is_none()));
        // Each names a command the editor really has.
        let schema = std::rc::Rc::new(rinch_editor_core::Schema::starter_kit());
        let doc = schema
            .branch(
                "doc",
                rinch_editor_core::Fragment::from_node(
                    schema
                        .branch("paragraph", rinch_editor_core::Fragment::empty())
                        .expect("paragraph"),
                ),
            )
            .expect("doc");
        let state = EditorState::create(schema, doc, rinch_editor_core::default_plugins());
        for command in commands.into_iter().flatten() {
            assert!(
                state.run(command).is_some(),
                "{command} runs on a paragraph"
            );
        }
    }

    #[test]
    fn spacers_and_layouts_go_in_whole_and_layouts_only_where_they_fit() {
        assert!(AddChoice::Spacer.figure().is_some());
        assert!(matches!(
            AddChoice::Button.figure().map(|b| b.kind),
            Some(ferropress_core::block::BlockKind::Button { .. })
        ));
        assert!(AddChoice::Button.fits_at(LAYOUT_DEPTH_MAX));
        assert!(AddChoice::Image.figure().is_none(), "the picker places it");
        let layouts = AddChoice::layouts();
        assert_eq!(layouts.len(), Preset::ALL.len());
        for choice in &layouts {
            let block = choice.figure().expect("a layout");
            ferropress_core::block::BlockTree::from_blocks(vec![block])
                .validate()
                .expect("a save keeps it");
            assert!(choice.fits_at(LAYOUT_DEPTH_MAX - 1));
            assert!(!choice.fits_at(LAYOUT_DEPTH_MAX));
        }
        assert!(AddChoice::Spacer.fits_at(LAYOUT_DEPTH_MAX));
        // The break goes in whole, and only in the post's own document.
        assert_eq!(
            AddChoice::More.figure().map(|b| b.kind),
            Some(ferropress_core::block::BlockKind::more())
        );
        assert!(AddChoice::More.fits_at(0));
        assert!(!AddChoice::More.fits_at(1));
    }

    #[test]
    fn each_preset_is_drawn_as_its_shares() {
        assert_eq!(preset_shares(Preset::Halves), ["1", "1"]);
        assert_eq!(preset_shares(Preset::ThirdTwoThirds), ["1", "2"]);
        assert_eq!(preset_shares(Preset::TwoThirdsThird), ["2", "1"]);
        assert_eq!(preset_shares(Preset::Quarters).len(), 4);
    }
}
