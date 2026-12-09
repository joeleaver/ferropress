//! Figures in the writing sheet (`design/revamp/figure.html`): an image block, or a
//! gallery of them, is the starter kit's `embed` atom pointing into the
//! [`figure_store`](super::figure_store) (see `ferropress_editor_bridge::figures`),
//! drawn by a node view as a card where the author edits it in place:
//!
//! - an image's caption (plain text; its existing formatting is kept, see
//!   `ferropress_editor_bridge::figure_edit::recaption`), alignment, link, width and
//!   alt text, and Replace / Remove;
//! - a gallery's images (add, move, remove, caption each) and its columns.
//!
//! Every edit holds the edited block under a new key and points the atom at it —
//! one undo step, which undo takes back. Text fields commit when they lose focus
//! (or on Enter in a one-line field), so a caption is one step, not one per letter.

mod gallery;
mod image;
mod model;

use ferropress_core::block::Block;
use ferropress_editor_bridge::figure_place::{Placement, place_figure};
use ferropress_editor_bridge::figures::{
    FIGURE_KIND_ATTR, FIGURE_KIND_GALLERY, FIGURE_KIND_IMAGE, FIGURE_REF_ATTR, figure_kind,
};
use rinch::prelude::*;
use rinch_editor_core::{Attrs, Fragment};
use rinch_web::{EditorHandle, NodeViewCtx, NodeViewSpec, SelectionAnchor};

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
    let Some(block) = current(ctx) else {
        return;
    };
    match edit(&block) {
        Ok(edited) => {
            error.set(String::new());
            if edited != block {
                commit(ctx, edited);
            }
        }
        Err(why) => error.set(why),
    }
}

/// Draw the editor's figure atoms as cards for as long as the calling component
/// is mounted. `picker` chooses a picture for Replace and a gallery's Add.
pub(super) fn register(editor: Signal<EditorHandle>, picker: Picker) {
    editor
        .get()
        .register_node_view(
            NodeViewSpec::new("embed", move |scope: &mut RenderScope, ctx: NodeViewCtx| {
                let kind = ctx.attrs.get().get_str(FIGURE_KIND_ATTR).map(str::to_owned);
                match kind.as_deref() {
                    Some(FIGURE_KIND_GALLERY) => gallery::gallery_card(scope, ctx, picker),
                    _ => image::image_card(scope, ctx, picker),
                }
            })
            .matches(|attrs| {
                matches!(
                    attrs.get_str(FIGURE_KIND_ATTR),
                    Some(FIGURE_KIND_IMAGE | FIGURE_KIND_GALLERY)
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
