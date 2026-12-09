//! Where a new figure atom goes in the editor's document.

use rinch_editor_core::{EditorState, Fragment, Node, Pos, Selection, Transaction};

/// How a new figure takes its place at the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// As rinch inserts a block: beside the paragraph the caret is in, splitting
    /// it when the caret is inside its text. An empty paragraph the caret is in
    /// stays, after the figure (the toolbar's Insert image: the author keeps
    /// writing below the picture).
    Beside,
    /// Like [`Beside`](Placement::Beside), but an empty paragraph the caret is in
    /// becomes the figure (the block handle's "+" menu opens an empty paragraph
    /// only to say where the figure goes).
    ReplacingEmpty,
}

/// The transaction putting the figure atom `node` at `at` in `state`, the caret
/// after it; `None` when the document can't take it there.
pub fn place_figure(
    state: &EditorState,
    at: Selection,
    node: Node,
    placement: Placement,
) -> Option<Transaction> {
    if placement == Placement::ReplacingEmpty
        && let Some((from, to)) = empty_paragraph(&state.doc, &at)
    {
        let mut tr = state.tr();
        let size = node.node_size();
        // Where the schema won't take a figure in the paragraph's place (say, a
        // list item's only paragraph), it goes beside it instead.
        if tr
            .replace_with(from, to, Fragment::from_node(node.clone()))
            .is_ok()
        {
            let after = Selection::near(tr.doc(), Pos(from + size), 1);
            tr.set_selection(after);
            return Some(tr);
        }
    }
    let mut tr = state.tr();
    tr.set_selection(at);
    tr.insert_block(node).ok()?;
    Some(tr)
}

/// The range of the empty paragraph a collapsed `at` sits in, if it does.
fn empty_paragraph(doc: &Node, at: &Selection) -> Option<(usize, usize)> {
    if !at.is_empty() {
        return None;
    }
    let r = doc.resolve(at.from()).ok()?;
    let depth = r.depth();
    let paragraph = r.parent();
    if depth == 0 || paragraph.type_name() != "paragraph" || paragraph.content_size() != 0 {
        return None;
    }
    Some((r.before(depth)?, r.after(depth)?))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use rinch_editor_core::{Attrs, Schema};

    use super::*;
    use crate::figures::{FIGURE_KIND_ATTR, FIGURE_KIND_IMAGE, FIGURE_REF_ATTR};

    /// A document of paragraphs with these texts, the caret at the start of the
    /// `caret`th one.
    fn state(texts: &[&str], caret: usize) -> EditorState {
        let schema = Schema::starter_kit();
        let paragraphs = texts
            .iter()
            .map(|t| {
                let text: Vec<_> = (!t.is_empty())
                    .then(|| crate::to_doc::text_node((*t).to_owned(), Vec::new()))
                    .into_iter()
                    .collect();
                crate::to_doc::branch("paragraph", BTreeMap::new(), text)
            })
            .collect();
        let doc = schema
            .node_from_doc(&crate::to_doc::branch("doc", BTreeMap::new(), paragraphs))
            .unwrap();
        let pos = 1 + texts[..caret].iter().map(|t| t.len() + 2).sum::<usize>();
        let s = EditorState::create(Rc::new(schema), doc, Vec::new());
        let mut tr = s.tr();
        tr.set_selection(Selection::cursor(Pos(pos)));
        s.apply(tr)
    }

    fn figure(s: &EditorState) -> Node {
        let attrs = Attrs::default()
            .with(FIGURE_KIND_ATTR, FIGURE_KIND_IMAGE)
            .with(FIGURE_REF_ATTR, "k");
        s.schema()
            .create_node("embed", attrs, Fragment::empty())
            .unwrap()
    }

    fn shape(s: &EditorState) -> Vec<String> {
        s.doc
            .content()
            .children()
            .iter()
            .map(|n| match n.type_name() {
                "paragraph" => format!("p:{}", text_of(n)),
                other => other.to_owned(),
            })
            .collect()
    }

    fn text_of(n: &Node) -> String {
        n.content()
            .children()
            .iter()
            .filter_map(|c| c.text())
            .collect()
    }

    fn placed(s: &EditorState, placement: Placement) -> EditorState {
        let tr = place_figure(s, s.selection.clone(), figure(s), placement).unwrap();
        s.apply(tr)
    }

    #[test]
    fn replacing_empty_turns_the_empty_paragraph_into_the_figure() {
        let s = state(&["before", "", "after"], 1);
        assert_eq!(
            shape(&placed(&s, Placement::ReplacingEmpty)),
            ["p:before", "embed", "p:after"]
        );
        // The toolbar's placement keeps it, below the figure.
        assert_eq!(
            shape(&placed(&s, Placement::Beside)),
            ["p:before", "embed", "p:", "p:after"]
        );
    }

    #[test]
    fn replacing_empty_in_a_list_item_puts_the_figure_in_the_item() {
        use crate::to_doc::branch;
        let schema = Schema::starter_kit();
        let item = branch(
            "list_item",
            BTreeMap::new(),
            vec![branch("paragraph", BTreeMap::new(), Vec::new())],
        );
        let list = branch("bullet_list", BTreeMap::new(), vec![item]);
        let doc = schema
            .node_from_doc(&branch("doc", BTreeMap::new(), vec![list]))
            .unwrap();
        let s = EditorState::create(Rc::new(schema), doc, Vec::new());
        let mut tr = s.tr();
        // Inside doc > bullet_list > list_item > paragraph.
        tr.set_selection(Selection::cursor(Pos(3)));
        let s = s.apply(tr);
        let s = placed(&s, Placement::ReplacingEmpty);
        let list = &s.doc.content().children()[0];
        let item = &list.content().children()[0];
        let kinds: Vec<_> = item
            .content()
            .children()
            .iter()
            .map(|n| n.type_name().to_owned())
            .collect();
        assert_eq!(kinds, ["embed"]);
    }

    #[test]
    fn replacing_empty_leaves_a_paragraph_with_text_alone() {
        let s = state(&["before", "after"], 1);
        assert_eq!(
            shape(&placed(&s, Placement::ReplacingEmpty)),
            ["p:before", "embed", "p:after"]
        );
    }
}
