//! What the block handle does to the document, as transactions on the editor's
//! state: move a top-level block up, down or to another place, delete one, and
//! open an empty paragraph below one for the "+" menu or after a selected figure
//! or separator on Enter. Pure (no view), so it is
//! unit tested here; `block_handles` draws the handle and runs these through
//! `EditorHandle::update`, so each is one undoable step.

use rinch_editor_core::{EditorState, Fragment, Node, Pos, Selection, Transaction};

/// Where each top-level block of `doc` starts (the position before it).
pub(super) fn block_starts(doc: &Node) -> Vec<usize> {
    let mut at = 0;
    (0..doc.child_count())
        .map(|i| {
            let start = at;
            at += doc.child(i).node_size();
            start
        })
        .collect()
}

/// The index of the top-level block holding `pos`, the last block for a
/// position at the very end.
pub(super) fn block_at(doc: &Node, pos: usize) -> Option<usize> {
    let starts = block_starts(doc);
    if starts.is_empty() {
        return None;
    }
    Some(starts.iter().rposition(|&s| s <= pos).unwrap_or(0))
}

/// Where block `index`'s first line is, for its margin anchor: the first text
/// position inside it — inside its first textblock, through any list or quote
/// around that — or the position before it when it holds no textblock (a rule).
/// `None` past the last block.
pub(super) fn first_line(doc: &Node, index: usize) -> Option<usize> {
    if index >= doc.child_count() {
        return None;
    }
    let mut pos = boundary(doc, index);
    let mut node = doc.child(index);
    loop {
        if node.is_textblock() {
            return Some(pos + 1);
        }
        if node.is_leaf() || node.child_count() == 0 {
            return Some(pos);
        }
        pos += 1;
        node = node.child(0);
    }
}

/// The position before block `index`, or the end of the document for
/// `index == child_count`.
fn boundary(doc: &Node, index: usize) -> usize {
    block_starts(doc)
        .get(index)
        .copied()
        .unwrap_or_else(|| doc.content_size())
}

/// Where a block dragged from `from` lands when dropped at boundary `to` (the
/// place before what is now block `to`; `child_count` is the end), as its new
/// index. `None` when that leaves it where it is.
pub(super) fn landing(from: usize, to: usize, count: usize) -> Option<usize> {
    if from >= count || to > count || to == from || to == from + 1 {
        return None;
    }
    Some(if to > from { to - 1 } else { to })
}

/// Move block `from` to boundary `to` (see [`landing`]), keeping the caret
/// where it was in the moved block, or at its start.
pub(super) fn move_block(state: &EditorState, from: usize, to: usize) -> Option<Transaction> {
    let doc = &state.doc;
    landing(from, to, doc.child_count())?;
    let node = doc.child(from).clone();
    let size = node.node_size();
    let start = boundary(doc, from);
    let head = state.selection.head().0;
    let inside = (start..start + size).contains(&head).then(|| head - start);
    let dest = if to > from {
        boundary(doc, to) - size
    } else {
        boundary(doc, to)
    };
    let mut tr = state.tr();
    tr.delete(start, start + size).ok()?;
    tr.replace_with(dest, dest, Fragment::from_node(node))
        .ok()?;
    let caret = Pos(dest + inside.unwrap_or(1));
    let selection = Selection::near(tr.doc(), caret, 1);
    tr.set_selection(selection);
    Some(tr)
}

/// Move block `index` one place up (`up`) or down; `None` at the edge.
pub(super) fn nudge(state: &EditorState, index: usize, up: bool) -> Option<Transaction> {
    if up {
        move_block(state, index, index.checked_sub(1)?)
    } else {
        move_block(state, index, index + 2)
    }
}

/// An empty paragraph.
fn empty_paragraph(state: &EditorState) -> Option<Node> {
    state.schema().branch("paragraph", Fragment::empty()).ok()
}

/// Delete block `index`. The document's only block becomes an empty paragraph
/// instead, as a document always has one. The caret goes to the block that
/// takes its place.
pub(super) fn delete_block(state: &EditorState, index: usize) -> Option<Transaction> {
    let doc = &state.doc;
    let count = doc.child_count();
    if index >= count {
        return None;
    }
    let start = boundary(doc, index);
    let end = start + doc.child(index).node_size();
    let mut tr = state.tr();
    if count == 1 {
        let blank = empty_paragraph(state)?;
        tr.replace_with(start, end, Fragment::from_node(blank))
            .ok()?;
    } else {
        tr.delete(start, end).ok()?;
    }
    let at = start.min(tr.doc().content_size().saturating_sub(1));
    let selection = Selection::near(tr.doc(), Pos(at + 1), 1);
    tr.set_selection(selection);
    Some(tr)
}

/// Open an empty paragraph below block `index`, with the caret in it: the "+"
/// menu then makes it the kind of block chosen.
pub(super) fn open_below(state: &EditorState, index: usize) -> Option<Transaction> {
    let doc = &state.doc;
    if index >= doc.child_count() {
        return None;
    }
    let at = boundary(doc, index + 1);
    let blank = empty_paragraph(state)?;
    let mut tr = state.tr();
    tr.replace_with(at, at, Fragment::from_node(blank)).ok()?;
    tr.set_selection(Selection::cursor(Pos(at + 1)));
    Some(tr)
}

/// Enter on a selected block atom (a figure or a separator): open an empty
/// paragraph right after it, with the caret in it, and keep the node. The
/// editor's own Enter replaces a selected node, which would throw a whole gallery
/// away, and is the only way past one that ends the post. `None` for any other
/// selection, and for an atom inside text (an inline image), which Enter replaces
/// as usual.
pub(super) fn paragraph_after_selected_block(state: &EditorState) -> Option<Transaction> {
    let Selection::Node(selected) = &state.selection else {
        return None;
    };
    if state
        .doc
        .resolve(selected.anchor)
        .ok()?
        .parent()
        .is_textblock()
    {
        return None;
    }
    let at = selected.head.0;
    let blank = empty_paragraph(state)?;
    let mut tr = state.tr();
    tr.replace_with(at, at, Fragment::from_node(blank)).ok()?;
    tr.set_selection(Selection::cursor(Pos(at + 1)));
    Some(tr)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use rinch_editor_core::{Schema, default_plugins};

    use super::*;

    fn para(schema: &Schema, text: &str) -> Node {
        let content = if text.is_empty() {
            Fragment::empty()
        } else {
            Fragment::from_node(schema.text(text).expect("text"))
        };
        schema.branch("paragraph", content).expect("paragraph")
    }

    fn state(blocks: &[&str]) -> EditorState {
        let schema = Rc::new(Schema::starter_kit());
        let doc = schema
            .branch(
                "doc",
                Fragment::from_children(blocks.iter().map(|t| para(&schema, t)).collect()),
            )
            .expect("doc");
        EditorState::create(schema, doc, default_plugins())
    }

    fn texts(doc: &Node) -> Vec<String> {
        (0..doc.child_count())
            .map(|i| {
                let block = doc.child(i);
                (0..block.child_count())
                    .filter_map(|j| block.child(j).text())
                    .collect::<String>()
            })
            .collect()
    }

    fn run(st: &EditorState, tr: Option<Transaction>) -> EditorState {
        st.apply(tr.expect("a transaction"))
    }

    #[test]
    fn a_blocks_first_line_is_inside_its_first_textblock() {
        let st = state(&["ab", "cde"]);
        assert_eq!(first_line(&st.doc, 0), Some(1));
        assert_eq!(first_line(&st.doc, 1), Some(5));
        assert_eq!(first_line(&st.doc, 2), None);

        // A list's first line is in its first item's paragraph: past the list's
        // and the item's opening tokens.
        let schema = st.schema();
        let item = schema
            .branch("list_item", Fragment::from_node(para(schema, "item")))
            .expect("item");
        let list = schema
            .branch("bullet_list", Fragment::from_node(item))
            .expect("list");
        let doc = schema
            .branch(
                "doc",
                Fragment::from_children(vec![para(schema, "ab"), list]),
            )
            .expect("doc");
        assert_eq!(first_line(&doc, 1), Some(4 + 3));
    }

    #[test]
    fn blocks_start_where_the_previous_ends() {
        let st = state(&["ab", "cde", ""]);
        // Each paragraph is its text plus its two tokens.
        assert_eq!(block_starts(&st.doc), [0, 4, 9]);
        assert_eq!(block_at(&st.doc, 0), Some(0));
        assert_eq!(block_at(&st.doc, 5), Some(1));
        assert_eq!(block_at(&st.doc, st.doc.content_size()), Some(2));
    }

    #[test]
    fn a_drop_beside_itself_is_no_move() {
        assert_eq!(landing(1, 1, 3), None);
        assert_eq!(landing(1, 2, 3), None);
        assert_eq!(landing(1, 0, 3), Some(0));
        assert_eq!(landing(0, 3, 3), Some(2));
        assert_eq!(landing(3, 0, 3), None);
        assert_eq!(landing(0, 4, 3), None);
    }

    #[test]
    fn a_block_moves_down_and_up() {
        let st = state(&["one", "two", "three"]);
        let down = run(&st, move_block(&st, 0, 3));
        assert_eq!(texts(&down.doc), ["two", "three", "one"]);
        let up = run(&st, move_block(&st, 2, 0));
        assert_eq!(texts(&up.doc), ["three", "one", "two"]);
        let mid = run(&st, move_block(&st, 0, 2));
        assert_eq!(texts(&mid.doc), ["two", "one", "three"]);
        assert!(move_block(&st, 1, 2).is_none());
    }

    #[test]
    fn the_caret_moves_with_its_block() {
        let st = state(&["one", "two", "three"]);
        // The caret after "tw" in "two" (block 1 starts at 5; text at 6).
        let mut tr = st.tr();
        tr.set_selection(Selection::cursor(Pos(8)));
        let st = st.apply(tr);
        let moved = run(&st, nudge(&st, 1, true));
        assert_eq!(texts(&moved.doc), ["two", "one", "three"]);
        assert_eq!(moved.selection.head(), Pos(3));
    }

    #[test]
    fn nudging_stops_at_the_edges() {
        let st = state(&["one", "two"]);
        assert!(nudge(&st, 0, true).is_none());
        assert!(nudge(&st, 1, false).is_none());
        let down = run(&st, nudge(&st, 0, false));
        assert_eq!(texts(&down.doc), ["two", "one"]);
    }

    #[test]
    fn deleting_a_block_keeps_the_others() {
        let st = state(&["one", "two", "three"]);
        let gone = run(&st, delete_block(&st, 1));
        assert_eq!(texts(&gone.doc), ["one", "three"]);
        let last = run(&st, delete_block(&st, 2));
        assert_eq!(texts(&last.doc), ["one", "two"]);
        assert!(delete_block(&st, 3).is_none());
    }

    #[test]
    fn the_only_block_is_emptied_not_removed() {
        let st = state(&["alone"]);
        let emptied = run(&st, delete_block(&st, 0));
        assert_eq!(texts(&emptied.doc), [""]);
        assert_eq!(emptied.doc.child(0).type_name(), "paragraph");
    }

    #[test]
    fn plus_opens_an_empty_paragraph_below_with_the_caret() {
        let st = state(&["one", "two"]);
        let opened = run(&st, open_below(&st, 0));
        assert_eq!(texts(&opened.doc), ["one", "", "two"]);
        assert_eq!(opened.selection.head(), Pos(6));
        let at_end = run(&st, open_below(&st, 1));
        assert_eq!(texts(&at_end.doc), ["one", "two", ""]);
        assert!(open_below(&st, 2).is_none());
    }

    fn with_rule(st: &EditorState) -> EditorState {
        let rule = st
            .schema()
            .create_node("horizontal_rule", Default::default(), Fragment::empty())
            .expect("rule");
        let mut tr = st.tr();
        tr.replace_with(4, 4, Fragment::from_node(rule))
            .expect("insert");
        st.apply(tr)
    }

    #[test]
    fn enter_on_a_selected_block_atom_opens_a_paragraph_after_it() {
        // [p "ab"][hr][p "cd"], the rule selected.
        let mut st = with_rule(&state(&["ab", "cd"]));
        st.selection = Selection::node_at(&st.doc, Pos(4)).expect("rule is selectable");
        let after = run(&st, paragraph_after_selected_block(&st));
        assert_eq!(after.doc.child_count(), 4);
        assert_eq!(after.doc.child(1).type_name(), "horizontal_rule");
        assert_eq!(texts(&after.doc), ["ab", "", "", "cd"]);
        assert_eq!(after.selection, Selection::cursor(Pos(6)));
    }

    #[test]
    fn enter_after_a_block_atom_that_ends_the_document() {
        let mut st = with_rule(&state(&["ab"]));
        assert_eq!(st.doc.child_count(), 2);
        st.selection = Selection::node_at(&st.doc, Pos(4)).expect("rule is selectable");
        let after = run(&st, paragraph_after_selected_block(&st));
        assert_eq!(after.doc.child_count(), 3);
        assert_eq!(after.doc.child(2).type_name(), "paragraph");
        assert_eq!(after.selection, Selection::cursor(Pos(6)));
    }

    #[test]
    fn enter_elsewhere_is_left_to_the_editor() {
        // A caret in text.
        let st = state(&["ab"]);
        assert!(paragraph_after_selected_block(&st).is_none());
        // A selected atom inside text (an inline image).
        let image = st
            .schema()
            .create_node(
                "image",
                rinch_editor_core::Attrs::default().with("src", "/media/0a1b"),
                Fragment::empty(),
            )
            .expect("image");
        let mut tr = st.tr();
        tr.replace_with(2, 2, Fragment::from_node(image))
            .expect("insert");
        let mut st = st.apply(tr);
        st.selection = Selection::node_at(&st.doc, Pos(2)).expect("image is selectable");
        assert!(paragraph_after_selected_block(&st).is_none());
    }
}
