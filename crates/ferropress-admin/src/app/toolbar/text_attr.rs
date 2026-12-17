//! A setting the toolbar gives whole paragraphs and headings (their alignment, their font
//! size), as an attribute of the editor's node: which blocks of the selection can carry
//! one, and the transaction that sets it. Pure (no view).

use rinch_editor_core::{AttrValue, EditorState, Node, Selection, SetNodeAttrStep, Transaction};

/// Each paragraph and heading the selection covers that can carry a setting: the position
/// before it, and its value of `attr` (`None` for the theme's own). Nothing inside a quote
/// (its paragraphs have no settings in the block tree: a quote is one block of text), and
/// no other kind of block.
pub(super) fn targets(
    doc: &Node,
    selection: &Selection,
    attr: &str,
) -> Vec<(usize, Option<String>)> {
    let mut found = Vec::new();
    for (from, to) in selection.ranges(doc) {
        doc.nodes_between(
            from.0,
            to.0,
            &mut |node, pos, _parent| match node.type_name() {
                "paragraph" | "heading" => {
                    found.push((pos, node.attrs().get_str(attr).map(str::to_owned)));
                    false
                }
                "blockquote" => false,
                _ => true,
            },
        );
    }
    found
}

/// The transaction that gives each of `targets` the `value` of `attr` (`None` takes it
/// off), leaving those that already have it. `None` when that changes nothing.
pub(super) fn set(
    state: &EditorState,
    targets: Vec<(usize, Option<String>)>,
    attr: &str,
    value: Option<&str>,
) -> Option<Transaction> {
    let mut tr = state.tr();
    for (pos, current) in targets {
        if current.as_deref() == value {
            continue;
        }
        // Changing an attribute moves nothing, so every `pos` stays valid.
        tr.step(Box::new(SetNodeAttrStep {
            pos,
            attr: attr.to_owned(),
            value: value.map(|v| AttrValue::Str(v.into())),
        }))
        .ok()?;
    }
    tr.doc_changed().then_some(tr)
}
