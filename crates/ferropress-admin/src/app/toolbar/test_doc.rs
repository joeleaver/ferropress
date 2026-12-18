//! A document for the toolbar's tests, holding every kind of block its settings meet:
//! headings and paragraphs (with and without settings), a list item, a quote and a code
//! block.

use std::rc::Rc;

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use ferropress_editor_bridge::{Figures, block_tree_json_to_node};
use rinch_editor_core::{EditorState, Node, Pos, Schema, Selection, default_plugins};

fn blk(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        children,
        style: None,
    }
}

fn runs(text: &str) -> Vec<InlineRun> {
    vec![InlineRun {
        text: text.to_owned(),
        marks: Vec::new(),
        href: None,
        new_window: false,
        color: None,
    }]
}

fn para(text: &str, align: Option<&str>, size: Option<&str>) -> Block {
    blk(
        BlockKind::Paragraph {
            runs: runs(text),
            align: align.map(str::to_owned),
            font_size: size.map(str::to_owned),
        },
        vec![],
    )
}

/// The document: each paragraph and heading with its alignment and font size.
pub(super) fn state() -> EditorState {
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::Heading {
                level: 2,
                runs: runs("Title"),
                align: Some("center".to_owned()),
                font_size: Some("x-large".to_owned()),
            },
            vec![],
        ),
        para("Plain", None, None),
        para("Even", Some("justify"), Some("huge")),
        blk(
            BlockKind::List { ordered: false },
            vec![para("Item", None, None)],
        ),
        blk(
            BlockKind::Quote {
                runs: runs("Quoted"),
            },
            vec![],
        ),
        blk(
            BlockKind::Code {
                language: None,
                source: "code".to_owned(),
            },
            vec![],
        ),
    ]);
    let schema = Rc::new(Schema::starter_kit());
    let doc = block_tree_json_to_node(&schema, &tree.to_json_value().unwrap(), &mut Figures::new())
        .expect("the editor takes the document");
    EditorState::create(schema, doc, default_plugins())
}

/// The position inside the textblock whose text is `text`, at its start.
fn inside(doc: &Node, text: &str) -> usize {
    let mut found = None;
    doc.nodes_between(0, doc.content_size(), &mut |node, pos, _| {
        if node.is_textblock() && found.is_none() {
            let own: String = (0..node.child_count())
                .filter_map(|i| node.child(i).text())
                .collect();
            if own == text {
                found = Some(pos + 1);
            }
        }
        true
    });
    found.unwrap_or_else(|| panic!("no block reads {text:?}"))
}

/// `st` with its caret at the start of `text`'s block.
pub(super) fn caret(st: &EditorState, text: &str) -> EditorState {
    let at = Pos(inside(&st.doc, text));
    let mut tr = st.tr();
    tr.set_selection(Selection::cursor(at));
    st.apply(tr)
}

/// `st` with `from`'s block through `to`'s selected.
pub(super) fn across(st: &EditorState, from: &str, to: &str) -> EditorState {
    let (a, b) = (inside(&st.doc, from), inside(&st.doc, to) + to.len());
    let mut tr = st.tr();
    tr.set_selection(Selection::text(Pos(a), Pos(b)));
    st.apply(tr)
}

/// The value of `attr` on `text`'s block.
pub(super) fn attr_of(st: &EditorState, text: &str, attr: &str) -> Option<String> {
    let at = st.doc.resolve(Pos(inside(&st.doc, text))).unwrap();
    at.parent().attrs().get_str(attr).map(str::to_owned)
}
