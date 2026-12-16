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

use rinch_editor_core::{AttrValue, EditorState, Node, Selection, SetNodeAttrStep, Transaction};

/// The editor attribute that carries a block's alignment.
const ATTR: &str = "text_align";

/// Each paragraph and heading the selection covers that can carry an alignment:
/// the position before it, and its alignment (`None` for the theme's own).
/// Nothing inside a quote, and no other kind of block.
fn targets(doc: &Node, selection: &Selection) -> Vec<(usize, Option<String>)> {
    let mut found = Vec::new();
    for (from, to) in selection.ranges(doc) {
        doc.nodes_between(
            from.0,
            to.0,
            &mut |node, pos, _parent| match node.type_name() {
                "paragraph" | "heading" => {
                    found.push((pos, node.attrs().get_str(ATTR).map(str::to_owned)));
                    false
                }
                "blockquote" => false,
                _ => true,
            },
        );
    }
    found
}

/// Whether the selection holds anything an alignment applies to: the buttons are
/// disabled when it doesn't (the caret in a quote or a code block).
pub(super) fn can_align(doc: &Node, selection: &Selection) -> bool {
    !targets(doc, selection).is_empty()
}

/// Whether `align` is on: every paragraph and heading in the selection has it.
pub(super) fn is_aligned(doc: &Node, selection: &Selection, align: &str) -> bool {
    let targets = targets(doc, selection);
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
    let targets = targets(&state.doc, &state.selection);
    if targets.is_empty() {
        return None;
    }
    let off = targets
        .iter()
        .all(|(_, current)| current.as_deref() == Some(align));
    let mut tr = state.tr();
    for (pos, current) in targets {
        let value = if off {
            None
        } else if current.as_deref() == Some(align) {
            continue;
        } else {
            Some(AttrValue::Str(align.into()))
        };
        // Changing an attribute moves nothing, so every `pos` stays valid.
        tr.step(Box::new(SetNodeAttrStep {
            pos,
            attr: ATTR.to_owned(),
            value,
        }))
        .ok()?;
    }
    tr.doc_changed().then_some(tr)
}

#[cfg(test)]
#[path = "text_align_tests.rs"]
mod tests;
