//! A link that opens a new window through the bridge: the editor's link mark's `target`
//! both ways, and on the Markdown path named in `markdown_omits`.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::JsonAttr::Str;

use crate::figures::Figures;
use crate::{
    block_tree_json_to_node, block_tree_to_editor_doc, editor_doc_to_block_tree,
    node_to_block_tree_json,
};

fn run(text: &str, href: Option<&str>, new_window: bool) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: Vec::new(),
        href: href.map(str::to_owned),
        new_window,
        color: None,
    }
}

fn tree(align: Option<&str>) -> BlockTree {
    BlockTree::from_blocks(vec![Block {
        uid: String::new(),
        kind: BlockKind::Paragraph {
            runs: runs(),
            align: align.map(str::to_owned),
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }])
}

/// Two links to one address, only the second in a new window.
fn runs() -> Vec<InlineRun> {
    vec![
        run("See ", None, false),
        run("here", Some("/map"), false),
        run(" or there", Some("/map"), true),
    ]
}

fn runs_in(tree: &BlockTree) -> &[InlineRun] {
    match &tree.blocks[0].kind {
        BlockKind::Paragraph { runs, .. } => runs,
        other => panic!("not a paragraph: {other:?}"),
    }
}

#[test]
fn a_new_window_is_the_link_marks_target_and_survives_the_editor() {
    let tree = tree(None);
    let figures = &mut Figures::new();
    let doc = block_tree_to_editor_doc(&tree, figures);
    let text = &doc.content[0].content;
    // A link in the same window has no target at all, as before there was one.
    assert_eq!(text[1].marks[0].attrs.get("target"), None);
    assert_eq!(
        text[2].marks[0].attrs.get("target"),
        Some(&Str("_blank".to_owned()))
    );

    let node = block_tree_json_to_node(
        &Schema::starter_kit(),
        &tree.to_json_value().unwrap(),
        figures,
    )
    .expect("the editor takes the document");
    let saved = node_to_block_tree_json(&node, figures).expect("saves");
    assert_eq!(runs_in(&BlockTree::from_json_value(saved).unwrap()), runs());
}

#[test]
fn a_pasted_links_other_targets_are_the_same_window() {
    let mut doc = block_tree_to_editor_doc(&tree(None), &mut Figures::new());
    for (node, target) in [(1, "_BLANK"), (2, "_top")] {
        doc.content[0].content[node].marks[0]
            .attrs
            .insert("target".to_owned(), Str(target.to_owned()));
    }
    let saved = editor_doc_to_block_tree(&doc, &Figures::new()).expect("saves");
    let windows: Vec<bool> = runs_in(&saved).iter().map(|r| r.new_window).collect();
    assert_eq!(windows, [false, true, false]);
}

#[cfg(feature = "markdown")]
#[test]
fn markdown_keeps_the_link_and_names_the_new_window() {
    use crate::markdown::block_tree_to_markdown;
    let out = block_tree_to_markdown(&tree(None));
    assert!(out.markdown.contains("](/map)"), "{}", out.markdown);
    assert!(!out.markdown.contains("_blank"), "{}", out.markdown);
    assert_eq!(
        out.omits,
        [
            "block 1: the new-window setting of a link (Markdown links have none: the link is \
          kept); edit it through the block JSON"
        ]
    );

    // With something else lost too, both are named.
    let omits = block_tree_to_markdown(&tree(Some("center"))).omits;
    assert_eq!(omits.len(), 1, "{omits:?}");
    assert!(
        omits[0].contains("the paragraph alignment `center`"),
        "{omits:?}"
    );
    assert!(
        omits[0].contains("and the new-window setting of a link"),
        "{omits:?}"
    );
}
