//! Figures in the writing sheet (`design/revamp/figure.html`): an image block, or a
//! gallery of them, is the starter kit's `embed` atom pointing into the
//! [`figure_store`](super::figure_store) (see `ferropress_editor_bridge::figures`),
//! drawn by a node view as a card where the author edits it in place:
//!
//! - an image's caption (plain text; its existing formatting is kept, see
//!   `ferropress_editor_bridge::figure_edit::recaption`), alignment, link, width and
//!   alt text, and Replace / Remove;
//! - a gallery's images (add, move, remove, caption each) and its columns;
//! - a layout's cells, drawn to scale (add, move, remove, size, align each, and
//!   write each one's blocks in a [cell editor](super::cell_editor)), and its
//!   gaps, spread, alignment, wrapping and stacking ([`layout`]);
//! - a spacer's height ([`spacer`]);
//! - a button's label, link, new-window choice and alignment ([`button`]);
//! - the read-more break's own link text ([`more`]);
//! - and, on a layout, a cell, an image, a gallery and a button, the block style the
//!   active theme offers for it ([`style_menu`]).
//!
//! Every edit holds the edited block under a new key and points the atom at it —
//! one undo step, which undo takes back. Text fields commit when they lose focus
//! (or on Enter in a one-line field), so a caption is one step, not one per letter.

mod button;
mod gallery;
mod image;
mod layout;
mod layout_cell;
mod layout_model;
mod layout_options;
mod model;
mod more;
mod spacer;
pub(super) mod style_menu;

use ferropress_core::block::Block;
use ferropress_editor_bridge::figure_place::{Placement, place_figure};
use ferropress_editor_bridge::figures::{
    FIGURE_KIND_ATTR, FIGURE_KIND_BUTTON, FIGURE_KIND_GALLERY, FIGURE_KIND_IMAGE,
    FIGURE_KIND_LAYOUT, FIGURE_KIND_MORE, FIGURE_KIND_SPACER, FIGURE_REF_ATTR, figure_kind,
};
use rinch::prelude::*;
use rinch_editor_core::{Attrs, Fragment};
use rinch_web::{EditorHandle, NodeViewCtx, NodeViewSpec, SelectionAnchor};

use super::cell_editor::CellEditor;
use super::figure_store;
use super::media_picker::Picker;

/// The figure the card's atom points at now (it follows undo and redo).
fn current(ctx: &NodeViewCtx) -> Option<Block> {
    ctx.attrs
        .get()
        .get_str(FIGURE_REF_ATTR)
        .and_then(figure_store::get)
}

/// Keep `block` as the card's figure: hold it under a new key and point the atom
/// at it (one undo step).
fn commit(ctx: &NodeViewCtx, block: Block) {
    if let Some(key) = figure_store::hold(block) {
        ctx.set_attrs(|attrs| *attrs = attrs.with(FIGURE_REF_ATTR, key));
    }
}

/// Apply `edit` to the card's figure and keep the result, or show why not in
/// `error` (cleared by an edit that is kept).
fn apply(
    ctx: &NodeViewCtx,
    error: Signal<String>,
    edit: impl FnOnce(&Block) -> Result<Block, String>,
) {
    match try_apply(ctx, edit) {
        Ok(()) => error.set(String::new()),
        Err(why) => error.set(why),
    }
}

/// Apply `edit` to the card's figure and keep the result (one undo step, none
/// when nothing changed); `Err` says why not. A figure that can't be read is
/// left alone.
fn try_apply(
    ctx: &NodeViewCtx,
    edit: impl FnOnce(&Block) -> Result<Block, String>,
) -> Result<(), String> {
    let Some(block) = current(ctx) else {
        return Err(
            "This block couldn\u{2019}t be read; remove it and insert it again.".to_owned(),
        );
    };
    let edited = edit(&block)?;
    if edited != block {
        commit(ctx, edited);
    }
    Ok(())
}

/// Where a figure card's editor sits: the cell editor that opens a layout's
/// cell, and how deep in layouts the editor's document is (0 for the post's own
/// document, 1 inside a cell of a layout in it, and so on).
#[derive(Clone, Copy)]
pub(super) struct Nesting {
    pub cells: CellEditor,
    pub depth: usize,
}

/// Draw the editor's figure atoms as cards for as long as the calling component
/// is mounted. `picker` chooses a picture for Replace and a gallery's Add;
/// `nesting` is where the editor sits, for its layouts' cells.
pub(super) fn register(editor: Signal<EditorHandle>, picker: Picker, nesting: Nesting) {
    editor
        .get()
        .register_node_view(
            NodeViewSpec::new("embed", move |scope: &mut RenderScope, ctx: NodeViewCtx| {
                let kind = ctx.attrs.get().get_str(FIGURE_KIND_ATTR).map(str::to_owned);
                let styles = nesting.cells.styles;
                match kind.as_deref() {
                    Some(FIGURE_KIND_GALLERY) => gallery::gallery_card(scope, ctx, picker, styles),
                    Some(FIGURE_KIND_LAYOUT) => layout::layout_card(scope, ctx, nesting),
                    Some(FIGURE_KIND_SPACER) => spacer::spacer_card(scope, ctx),
                    Some(FIGURE_KIND_BUTTON) => button::button_card(scope, ctx, styles),
                    Some(FIGURE_KIND_MORE) => more::more_card(scope, ctx),
                    _ => image::image_card(scope, ctx, picker, styles),
                }
            })
            .matches(|attrs| {
                matches!(
                    attrs.get_str(FIGURE_KIND_ATTR),
                    Some(
                        FIGURE_KIND_IMAGE
                            | FIGURE_KIND_GALLERY
                            | FIGURE_KIND_LAYOUT
                            | FIGURE_KIND_SPACER
                            | FIGURE_KIND_BUTTON
                            | FIGURE_KIND_MORE
                    )
                )
            }),
        )
        .keep();
}

/// The atom attributes for `block`, held in the store; `None` when it isn't a
/// figure.
fn atom_attrs(block: Block) -> Option<Attrs> {
    let kind = figure_kind(&block.kind)?;
    let key = figure_store::hold(block)?;
    Some(
        Attrs::default()
            .with(FIGURE_KIND_ATTR, kind)
            .with(FIGURE_REF_ATTR, key),
    )
}

/// Insert `block` as a figure where `anchor` points now (one undo step), placed
/// by `placement`: a caret inside a paragraph splits it, as inserting a rule does,
/// and with [`Placement::ReplacingEmpty`] an empty paragraph becomes the figure.
/// `false` when the place is gone or the editor refuses the edit.
pub(super) fn insert_figure_at(
    editor: &EditorHandle,
    anchor: &SelectionAnchor,
    block: Block,
    placement: Placement,
) -> bool {
    let Some(at) = anchor.selection() else {
        return false;
    };
    let Some(attrs) = atom_attrs(block) else {
        return false;
    };
    editor.update(move |state| {
        let node = state
            .schema()
            .create_node("embed", attrs, Fragment::empty())
            .ok()?;
        place_figure(state, at, node, placement)
    })
}
