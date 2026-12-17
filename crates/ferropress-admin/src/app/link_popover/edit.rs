//! What the link popover does to the document: link the selection to an address, in a
//! new tab or not. Pure (no view), so it is unit tested here; the popover runs [`link`]
//! through `EditorHandle::update`, so Apply is one undoable step.
//!
//! rinch's own `toggle_link` sets a link's `href` only. The link mark also has a
//! `target`, which the editor's schema, its HTML and the block-tree bridge all carry.

use rinch_editor_core::{AttrValue, Attrs, EditorState, Mark, Node, Selection, Transaction};

/// The `target` of a link that opens in a new tab.
const NEW_TAB: &str = "_blank";

/// Every link mark in `from..to`, in document order, each once.
fn links(doc: &Node, from: usize, to: usize) -> Vec<Mark> {
    let mut found: Vec<Mark> = Vec::new();
    doc.nodes_between(from, to, &mut |node, _pos, _parent| {
        for mark in node.marks() {
            if mark.type_name() == "link" && !found.contains(mark) {
                found.push(mark.clone());
            }
        }
        true
    });
    found
}

/// Whether the first link in `range` opens in a new tab (the link whose address the
/// popover shows). `false` when there is no link.
pub(super) fn opens_new_tab(doc: &Node, range: &Selection) -> bool {
    range
        .ranges(doc)
        .into_iter()
        .find_map(|(from, to)| links(doc, from.0, to.0).into_iter().next())
        .is_some_and(|link| {
            link.attrs
                .get_str("target")
                .is_some_and(|t| t.trim().eq_ignore_ascii_case(NEW_TAB))
        })
}

/// The transaction that links the selection to `href`, replacing any link in it. `None`
/// when there is nothing selected to link.
pub(super) fn link(state: &EditorState, href: &str, new_tab: bool) -> Option<Transaction> {
    if state.selection.is_empty() {
        return None;
    }
    let link = state.schema().mark_type("link")?.clone();
    let mut attrs = vec![("href", AttrValue::from(href))];
    if new_tab {
        attrs.push(("target", AttrValue::from(NEW_TAB)));
    }
    let mark = Mark::new(link, Attrs::from_iter(attrs));
    let mut tr = state.tr();
    // A mark moves nothing, so every range stays valid.
    for (from, to) in state.selection.ranges(&state.doc) {
        // The editor lets text carry two links at once, so the old ones come off first.
        for old in links(&state.doc, from.0, to.0) {
            tr.remove_mark(from.0, to.0, old).ok()?;
        }
        tr.add_mark(from.0, to.0, mark.clone()).ok()?;
    }
    Some(tr)
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
