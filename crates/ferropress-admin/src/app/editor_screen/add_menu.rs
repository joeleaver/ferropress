//! What the block handle's "+" menu adds below a block: the text blocks (made by
//! an editor command on the empty paragraph opened for them), the figures a
//! picker fills (an image, a gallery), a separator, a spacer, and a layout in one
//! of the [`Preset`] shapes, each drawn in the menu as its row of cells. In a
//! form's body it also adds the form's fields, one per [`FieldType`], and its submit
//! button; in a post or page, a form to show (picked from the site's forms).

use ferropress_core::LAYOUT_DEPTH_MAX;
use ferropress_core::block::Block;
use ferropress_editor_bridge::form_edit::{FieldType, new_field, new_submit};
use ferropress_editor_bridge::layout_edit::{Preset, layout_of, spacer};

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
    Layout(Preset),
    /// A form's field of this kind (in a form's body only).
    Field(FieldType),
    /// A form's submit button (in a form's body only).
    Submit,
}

impl AddChoice {
    /// The menu's blocks, in order; the layouts follow under their own heading.
    pub(super) const BLOCKS: [AddChoice; 11] = [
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
    ];

    /// The menu's form inputs, for a form's body: a field of each kind, then the
    /// submit button.
    pub(super) fn fields() -> Vec<AddChoice> {
        FieldType::ALL
            .into_iter()
            .map(AddChoice::Field)
            .chain(std::iter::once(AddChoice::Submit))
            .collect()
    }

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
            AddChoice::Layout(preset) => preset.label(),
            AddChoice::Field(ty) => ty.label(),
            AddChoice::Submit => "Submit button",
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
            | AddChoice::Layout(_)
            | AddChoice::Field(_)
            | AddChoice::Submit => None,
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
    /// picker): a spacer, a layout of empty cells, or a form's field (named apart
    /// from the `taken` names) or submit button.
    pub(super) fn figure(self, taken: &[String]) -> Option<Block> {
        match self {
            AddChoice::Spacer => Some(spacer()),
            AddChoice::Layout(preset) => Some(layout_of(preset)),
            AddChoice::Field(ty) => Some(new_field(ty, taken)),
            AddChoice::Submit => Some(new_submit()),
            _ => None,
        }
    }

    /// Whether it can go in an editor `depth` layouts deep (0: the document
    /// itself): a layout only where it would not nest past `LAYOUT_DEPTH_MAX`.
    pub(super) fn fits_at(self, depth: usize) -> bool {
        !matches!(self, AddChoice::Layout(_)) || depth < LAYOUT_DEPTH_MAX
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
        assert!(AddChoice::Spacer.figure(&[]).is_some());
        assert!(
            AddChoice::Image.figure(&[]).is_none(),
            "the picker places it"
        );
        let layouts = AddChoice::layouts();
        assert_eq!(layouts.len(), Preset::ALL.len());
        for choice in &layouts {
            let block = choice.figure(&[]).expect("a layout");
            ferropress_core::block::BlockTree::from_blocks(vec![block])
                .validate()
                .expect("a save keeps it");
            assert!(choice.fits_at(LAYOUT_DEPTH_MAX - 1));
            assert!(!choice.fits_at(LAYOUT_DEPTH_MAX));
        }
        assert!(AddChoice::Spacer.fits_at(LAYOUT_DEPTH_MAX));
    }

    #[test]
    fn a_forms_inputs_are_made_whole_and_named_apart() {
        let fields = AddChoice::fields();
        assert_eq!(fields.len(), FieldType::ALL.len() + 1);
        assert_eq!(fields.last(), Some(&AddChoice::Submit));
        assert!(fields.iter().all(|c| c.command().is_none()));
        let taken = vec!["email".to_owned()];
        let Some(block) = AddChoice::Field(FieldType::Email).figure(&taken) else {
            panic!("a field");
        };
        let ferropress_core::block::BlockKind::FormField { name, .. } = &block.kind else {
            panic!("a field");
        };
        assert_eq!(name, "email_2");
        let body = vec![block, AddChoice::Submit.figure(&[]).expect("a button")];
        ferropress_core::block::BlockTree::from_blocks(body)
            .validate_form_body()
            .expect("a save keeps it");
    }

    #[test]
    fn each_preset_is_drawn_as_its_shares() {
        assert_eq!(preset_shares(Preset::Halves), ["1", "1"]);
        assert_eq!(preset_shares(Preset::ThirdTwoThirds), ["1", "2"]);
        assert_eq!(preset_shares(Preset::TwoThirdsThird), ["2", "1"]);
        assert_eq!(preset_shares(Preset::Quarters).len(), 4);
    }
}
