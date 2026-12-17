//! What the toolbar's alignment buttons do to the document: set the alignment of
//! the paragraphs and headings in the selection, or take it off. Pure (no view),
//! so it is unit tested here; the toolbar runs [`align`] through
//! `EditorHandle::update`, so a press is one undoable step.
//!
//! rinch's own `setTextAlign*` commands align every paragraph in the selection and
//! can't take an alignment off. Ferropress needs both differently: a quote's
//! paragraphs have no alignment in the block tree (a quote is one block of text),
//! so they are left alone; and pressing the alignment that is already on goes back
//! to the theme's own, which is no alignment at all, not `left`.

use rinch_editor_core::{EditorState, Node, Selection, Transaction};

use super::text_attr::{set, targets};

/// The editor attribute that carries a block's alignment.
const ATTR: &str = "text_align";

/// Whether the selection holds anything an alignment applies to: the buttons are
/// disabled when it doesn't (the caret in a quote or a code block).
pub(super) fn can_align(doc: &Node, selection: &Selection) -> bool {
    !targets(doc, selection, ATTR).is_empty()
}

/// Whether `align` is on: every paragraph and heading in the selection has it.
pub(super) fn is_aligned(doc: &Node, selection: &Selection, align: &str) -> bool {
    let targets = targets(doc, selection, ATTR);
    !targets.is_empty()
        && targets
            .iter()
            .all(|(_, current)| current.as_deref() == Some(align))
}

/// The transaction a press of `align`'s button makes: when it is already on
/// ([`is_aligned`]), it takes the alignment off every paragraph and heading in the
/// selection; otherwise it sets `align` on each that hasn't it. `None` when the
/// selection holds nothing an alignment applies to.
pub(super) fn align(state: &EditorState, align: &str) -> Option<Transaction> {
    let targets = targets(&state.doc, &state.selection, ATTR);
    let off = targets
        .iter()
        .all(|(_, current)| current.as_deref() == Some(align));
    set(state, targets, ATTR, (!off).then_some(align))
}

#[cfg(test)]
#[path = "text_align_tests.rs"]
mod tests;
