//! Fenced code in and out: every code block an agent can write reads as a `Code`
//! block and is written back as the same fence, with nothing reported left out.

use std::collections::BTreeMap;

use ferropress_core::block::{BlockKind, BlockTree};
use rinch_editor_core::serialize::{DocNode, JsonAttr};
use serde_json::json;

use super::{block_tree_to_markdown, markdown_to_block_tree};

/// Read `md`, check it is one `Code` block of `language` and `source`, write it
/// back, check that is complete and reads back to the same block, and return it
/// (the writer leaves off the final newline).
fn code_round_trip(md: &str, language: Option<&str>, source: &str) -> String {
    let tree = markdown_to_block_tree(md).unwrap_or_else(|e| panic!("{md:?}: {e}"));
    assert_eq!(tree.blocks.len(), 1, "{md:?}: {tree:?}");
    assert_eq!(
        tree.blocks[0].kind,
        BlockKind::Code {
            language: language.map(str::to_owned),
            source: source.to_owned(),
        },
        "{md:?}"
    );
    let out = block_tree_to_markdown(&tree);
    assert!(out.complete, "{md:?}: {:?}\n{}", out.omits, out.markdown);
    let again =
        markdown_to_block_tree(&out.markdown).unwrap_or_else(|e| panic!("{:?}: {e}", out.markdown));
    assert_eq!(
        again.blocks.iter().map(|b| &b.kind).collect::<Vec<_>>(),
        vec![&tree.blocks[0].kind],
        "{:?}",
        out.markdown
    );
    out.markdown
}

/// The bug from a live site: a fence with no language (ASCII art) was refused as
/// "a `code_block`, which posts and pages have no place for".
#[test]
fn a_fence_with_no_language_is_a_code_block() {
    let md = "```\n.:..::.::-::\n```\n";
    assert_eq!(
        code_round_trip(md, None, ".:..::.::-::"),
        md.trim_end_matches('\n')
    );
}

#[test]
fn a_fence_with_a_language_keeps_it() {
    let md = "```rust\nfn main() {}\n```\n";
    assert_eq!(
        code_round_trip(md, Some("rust"), "fn main() {}"),
        md.trim_end_matches('\n')
    );
}

#[test]
fn ascii_art_is_kept_character_for_character() {
    let art = "   .:..::.::-::.\n  /\\_/\\  \\\\ ||\n\n\t( o.o )\t \n ~~~ *** ___ ### `x` <b> &amp; [a](b)  ";
    let md = format!("```\n{art}\n```\n");
    assert_eq!(code_round_trip(&md, None, art), md.trim_end_matches('\n'));
}

#[test]
fn blank_lines_at_either_end_of_the_code_are_kept() {
    let md = "```\n\nmiddle\n\n```\n";
    assert_eq!(
        code_round_trip(md, None, "\nmiddle\n"),
        md.trim_end_matches('\n')
    );
}

#[test]
fn an_empty_fence_is_an_empty_code_block() {
    let md = code_round_trip("```\n```\n", None, "");
    assert!(md.starts_with("```"), "{md:?}");
    let md = code_round_trip("```js\n```\n", Some("js"), "");
    assert!(md.starts_with("```js"), "{md:?}");
}

#[test]
fn code_holding_a_fence_is_written_with_a_longer_one() {
    let source = "before\n```\ninside\n```\nafter";
    let md = format!("````\n{source}\n````\n");
    let out = code_round_trip(&md, None, source);
    assert!(out.starts_with("````\n"), "{out:?}");
}

#[test]
fn tilde_fences_and_crlf_line_endings_read_as_code() {
    code_round_trip("~~~\nx = 1\n~~~\n", None, "x = 1");
    code_round_trip("```\r\na\r\nb\r\n```\r\n", None, "a\nb");
}

#[test]
fn parked_embeds_and_plugin_blocks_still_revive() {
    let md = "```fp:embed\n{\"provider\":\"vimeo\",\"url\":\"https://vimeo.com/1\"}\n```\n\n\
              ```\nplain\n```\n\n\
              ```fp:custom\n{\"plugin\":\"gallery\",\"name\":\"grid\",\"data\":{\"columns\":3}}\n```\n";
    let tree = markdown_to_block_tree(md).expect("valid");
    let kinds: Vec<_> = tree.blocks.iter().map(|b| b.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            BlockKind::Embed {
                provider: "vimeo".to_owned(),
                url: "https://vimeo.com/1".to_owned(),
            },
            BlockKind::Code {
                language: None,
                source: "plain".to_owned(),
            },
            BlockKind::Custom {
                plugin: "gallery".to_owned(),
                name: "grid".to_owned(),
                data: json!({"columns": 3}),
            },
        ]
    );
    let out = block_tree_to_markdown(&tree);
    assert!(out.complete, "{:?}", out.omits);
    assert!(
        out.markdown.contains("\n```\nplain\n```\n"),
        "{}",
        out.markdown
    );
}

/// A block tree saying `"language": ""` means no language: written as a bare
/// fence, and read back as `None`, not reported as a loss.
#[test]
fn an_empty_language_in_a_tree_is_no_language() {
    let tree = BlockTree::from_blocks(vec![ferropress_core::block::Block {
        uid: String::new(),
        kind: BlockKind::Code {
            language: Some(String::new()),
            source: "x".to_owned(),
        },
        children: Vec::new(),
        style: None,
    }]);
    let out = block_tree_to_markdown(&tree);
    assert_eq!(out.markdown, "```\nx\n```");
    let read = markdown_to_block_tree(&out.markdown).expect("valid");
    assert_eq!(
        read.blocks[0].kind,
        BlockKind::Code {
            language: None,
            source: "x".to_owned(),
        }
    );
}

fn node(node_type: &str, attrs: &[(&str, JsonAttr)], content: Vec<DocNode>) -> DocNode {
    DocNode {
        node_type: node_type.to_owned(),
        attrs: attrs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect::<BTreeMap<_, _>>(),
        content,
        text: None,
        marks: Vec::new(),
    }
}

fn text(t: &str) -> DocNode {
    DocNode {
        text: Some(t.to_owned()),
        ..node("text", &[], Vec::new())
    }
}

/// A node the tree keeps, but changed, is described by what changed: not as a
/// node posts and pages have no place for.
#[test]
fn a_node_kept_changed_says_what_changed() {
    let read = node("doc", &[], vec![node("code_block", &[], vec![text("art")])]);
    let kept = node(
        "doc",
        &[],
        vec![node(
            "code_block",
            &[("language", JsonAttr::Str(String::new()))],
            vec![text("art")],
        )],
    );
    let (at, what) = super::unkept::first(&read, &kept).expect("they differ");
    assert_eq!(at, "block 1");
    assert!(
        what.starts_with("a code block that a post or page body would keep changed (`language` unset becomes \"\")"),
        "{what}"
    );
    assert!(!what.contains("no place for"), "{what}");

    // Text kept differently is named as its text.
    let read = node("doc", &[], vec![node("paragraph", &[], vec![text("a")])]);
    let kept = node("doc", &[], vec![node("paragraph", &[], vec![text("b")])]);
    let (at, what) = super::unkept::first(&read, &kept).expect("they differ");
    assert_eq!(at, "block 1");
    assert!(what.starts_with("a text that"), "{what}");
    assert!(what.contains("(its text)"), "{what}");

    // Only the attributes the tree doesn't keep are named as not kept: a code
    // block's `language` is kept, so a code block that differs otherwise is
    // described by what changed.
    let rust = [("language", JsonAttr::Str("rust".to_owned()))];
    let read = node(
        "doc",
        &[],
        vec![node(
            "code_block",
            &[rust[0].clone(), ("wrap", JsonAttr::Bool(true))],
            vec![text("x")],
        )],
    );
    let kept = node("doc", &[], vec![node("code_block", &rust, vec![text("x")])]);
    let (_, what) = super::unkept::first(&read, &kept).expect("they differ");
    assert!(
        what.starts_with("a code block with attributes posts and pages don't keep (wrap)"),
        "{what}"
    );
    let read = node("doc", &[], vec![node("code_block", &rust, vec![text("x")])]);
    let kept = node("doc", &[], vec![node("code_block", &rust, Vec::new())]);
    let (_, what) = super::unkept::first(&read, &kept).expect("they differ");
    assert!(
        what.starts_with("a code block that a post or page body would keep changed (its contents)"),
        "{what}"
    );
}

/// An indented code block is code with no language, written back as a fence.
#[test]
fn an_indented_code_block_is_code_with_no_language() {
    let out = code_round_trip("    let x = 1;\n      y\n", None, "let x = 1;\n  y");
    assert_eq!(out, "```\nlet x = 1;\n  y\n```");
}
