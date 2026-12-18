//! Text colour in Markdown: `<span style="color:C">`, a theme colour by its bare name.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};

use super::{block_tree_to_markdown, markdown_to_block_tree};

fn run(text: &str, color: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: Vec::new(),
        href: None,
        new_window: false,
        color: color.map(str::to_owned),
    }
}

fn para(runs: Vec<InlineRun>) -> BlockTree {
    BlockTree::from_blocks(vec![Block {
        uid: String::new(),
        kind: BlockKind::Paragraph {
            runs,
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }])
}

fn runs(tree: &BlockTree) -> Vec<(String, Option<String>)> {
    match &tree.blocks[0].kind {
        BlockKind::Paragraph { runs, .. } => runs
            .iter()
            .map(|r| (r.text.clone(), r.color.clone()))
            .collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_theme_colour_and_an_exact_one_round_trip() {
    let tree = para(vec![
        run("plain ", None),
        run("themed", Some("accent")),
        run(" and ", None),
        run("exact", Some("#33cccc")),
    ]);
    let out = block_tree_to_markdown(&tree);
    assert!(out.complete, "{:?}\n{}", out.omits, out.markdown);
    assert!(
        out.markdown
            .contains("<span style=\"color:accent\">themed</span>"),
        "{}",
        out.markdown
    );
    assert!(
        out.markdown
            .contains("<span style=\"color:#33cccc\">exact</span>"),
        "{}",
        out.markdown
    );
    let read = markdown_to_block_tree(&out.markdown).expect("reads");
    assert_eq!(runs(&read), runs(&tree));
}

#[test]
fn a_letters_only_colour_is_the_themes_and_other_css_colours_are_exact() {
    let read = markdown_to_block_tree(
        "<span style=\"color:red\">a</span> <span style=\"color:rgb(51, 204, 204)\">b</span> \
         <span style=\"color:#3CC\">c</span>\n",
    )
    .expect("reads");
    let got: Vec<_> = runs(&read)
        .into_iter()
        .filter_map(|(text, color)| color.map(|c| (text, c)))
        .collect();
    assert_eq!(
        got,
        [
            ("a".to_owned(), "red".to_owned()),
            ("b".to_owned(), "#33cccc".to_owned()),
            ("c".to_owned(), "#33cccc".to_owned()),
        ]
    );
}

#[test]
fn a_colour_that_is_no_text_colour_is_refused() {
    for md in [
        "x <span style=\"color:Red\">hi</span>\n",
        "x <span style=\"color:rgb(1,2,3,4,5)\">hi</span>\n",
    ] {
        let e = markdown_to_block_tree(md).expect_err(md).to_string();
        assert!(e.contains("a text colour that is neither"), "{e}");
    }
}

#[test]
fn a_run_colour_markdown_cant_carry_is_reported() {
    // Not one a validated body holds; written from a tree nobody checked.
    let out = block_tree_to_markdown(&para(vec![run("x", Some("Red;"))]));
    assert!(!out.complete);
    assert!(
        out.omits.iter().any(|o| o.contains("no text colour")),
        "{:?}",
        out.omits
    );
}
