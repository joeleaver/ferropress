//! Markdown → tree: the mapping of every supported construct.

mod common;

use common::*;
use ferropress_core::BlockKind;
use ferropress_markdown::markdown_to_tree;

#[test]
fn paragraphs_and_headings() {
    assert_eq!(
        parse("# One\n\nSetext two\n----------\n\n###### Six ######\n\nBody\ntext\n"),
        tree(vec![
            heading(1, vec![text("One")]),
            heading(2, vec![text("Setext two")]),
            heading(6, vec![text("Six")]),
            // A soft break is a space.
            p("Body text"),
        ])
    );
}

#[test]
fn empty_input_is_an_empty_tree() {
    assert_eq!(parse(""), tree(vec![]));
    assert_eq!(parse("\n\n  \n"), tree(vec![]));
}

#[test]
fn blocks_get_fresh_distinct_uids() {
    let t = markdown_to_tree("a\n\n- b\n- c\n").unwrap();
    let mut uids = vec![t.blocks[0].uid.clone(), t.blocks[1].uid.clone()];
    uids.extend(t.blocks[1].children.iter().map(|c| c.uid.clone()));
    for uid in &uids {
        assert!(uuid::Uuid::parse_str(uid).is_ok(), "{uid} is not a uuid");
    }
    uids.sort();
    uids.dedup();
    assert_eq!(uids.len(), 4);
}

#[test]
fn hard_break_is_a_newline_soft_break_a_space() {
    assert_eq!(parse("a\\\nb  \nc\nd"), tree(vec![p("a\nb\nc d")]));
}

#[test]
fn inline_marks_use_the_editor_names() {
    assert_eq!(
        parse("*i* _i_ **b** __b__ ~~s~~ ~s~ `c` ***bi***"),
        tree(vec![para(vec![
            marked("i", &["italic"]),
            text(" "),
            marked("i", &["italic"]),
            text(" "),
            marked("b", &["bold"]),
            text(" "),
            marked("b", &["bold"]),
            text(" "),
            marked("s", &["strike"]),
            text(" "),
            marked("s", &["strike"]),
            text(" "),
            marked("c", &["code"]),
            text(" "),
            marked("bi", &["bold", "italic"]),
        ])])
    );
}

#[test]
fn nested_marks_combine_and_adjacent_runs_merge() {
    assert_eq!(
        parse("**bold *both* `code`** and *it**al**ic*"),
        tree(vec![para(vec![
            marked("bold ", &["bold"]),
            marked("both", &["bold", "italic"]),
            marked(" ", &["bold"]),
            marked("code", &["bold", "code"]),
            text(" and "),
            marked("it", &["italic"]),
            marked("al", &["bold", "italic"]),
            marked("ic", &["italic"]),
        ])])
    );
    // Text split by an escape or an entity is one run.
    assert_eq!(parse("a\\*b&amp;c"), tree(vec![p("a*b&c")]));
}

#[test]
fn links_put_href_on_their_runs() {
    assert_eq!(
        parse(
            "[site](https://example.com) [**bold** link](/x) <https://auto.example> \
             <me@example.com> [ref]\n\n[ref]: /target"
        ),
        tree(vec![para(vec![
            link("site", &[], "https://example.com"),
            text(" "),
            link("bold", &["bold"], "/x"),
            link(" link", &[], "/x"),
            text(" "),
            link("https://auto.example", &[], "https://auto.example"),
            text(" "),
            link("me@example.com", &[], "mailto:me@example.com"),
            text(" "),
            link("ref", &[], "/target"),
        ])])
    );
}

#[test]
fn unsafe_link_schemes_are_kept_for_the_renderer_to_gate() {
    assert_eq!(
        parse("[x](javascript:alert(1))"),
        tree(vec![para(vec![link("x", &[], "javascript:alert(1)")])])
    );
}

#[test]
fn adjacent_links_to_the_same_href_merge() {
    assert_eq!(
        parse("[a](/u)[b](/u)"),
        tree(vec![para(vec![link("ab", &[], "/u")])])
    );
}

#[test]
fn blockquote_paragraphs_become_quotes() {
    assert_eq!(
        parse("> first *one*\n> still first\n>\n> second\n\n>\n"),
        tree(vec![
            quote(vec![
                text("first "),
                marked("one", &["italic"]),
                text(" still first")
            ]),
            quote(vec![text("second")]),
            quote(vec![]),
        ])
    );
}

#[test]
fn code_blocks_take_the_first_info_word_and_drop_the_final_newline() {
    assert_eq!(
        parse(
            "```rust ignore\nfn x() {}\n```\n\n~~~\n~~~\n\n    indented\n      more\n\n```\n\n\n```\n"
        ),
        tree(vec![
            code(Some("rust"), "fn x() {}"),
            code(None, ""),
            code(None, "indented\n  more"),
            code(None, "\n"),
        ])
    );
}

#[test]
fn code_block_info_escapes_and_entities_are_decoded() {
    assert_eq!(
        parse("```c\\+\\+\nx\n```\n\n```&amp;\ny\n```"),
        tree(vec![code(Some("c++"), "x"), code(Some("&"), "y")])
    );
}

#[test]
fn media_images_become_image_blocks() {
    let md = format!("![A *cat* `pic`](/media/{UUID})\n\n![](/media/{UUID})\n");
    assert_eq!(
        parse(&md),
        tree(vec![image(UUID, "A cat pic"), image(UUID, "")])
    );
}

#[test]
fn reference_style_media_images_are_accepted() {
    let md = format!("![cat][c]\n\n[c]: /media/{UUID}\n");
    assert_eq!(parse(&md), tree(vec![image(UUID, "cat")]));
}

#[test]
fn bullet_and_ordered_lists() {
    assert_eq!(
        parse("- a\n- *b*\n\n1. one\n2. two\n\n* loose\n\n* list\n"),
        tree(vec![
            list(false, vec![p("a"), para(vec![marked("b", &["italic"])])]),
            list(true, vec![p("one"), p("two")]),
            list(false, vec![p("loose"), p("list")]),
        ])
    );
}

#[test]
fn nested_lists_follow_the_editor_convention() {
    assert_eq!(
        parse("- a\n  1. a1\n  2. a2\n- b\n-\n  - only nested\n- - also only nested\n"),
        tree(vec![list(
            false,
            vec![
                p("a"),
                list(true, vec![p("a1"), p("a2")]),
                p("b"),
                list(false, vec![p("only nested")]),
                list(false, vec![p("also only nested")]),
            ]
        )])
    );
}

#[test]
fn list_items_may_hold_code_images_quotes_and_be_empty() {
    let md = format!("- ```sh\n  ls\n  ```\n- ![pic](/media/{UUID})\n- > said\n-\n- after empty\n");
    assert_eq!(
        parse(&md),
        tree(vec![list(
            false,
            vec![
                code(Some("sh"), "ls"),
                image(UUID, "pic"),
                quote(vec![text("said")]),
                para(vec![]),
                p("after empty"),
            ]
        )])
    );
}

#[test]
fn ordered_list_starting_at_one_with_either_delimiter() {
    assert_eq!(
        parse("1) a\n2) b\n"),
        tree(vec![list(true, vec![p("a"), p("b")])])
    );
}

#[test]
fn heading_levels_map_one_to_one() {
    for level in 1..=6u8 {
        let md = format!("{} h", "#".repeat(usize::from(level)));
        let t = parse(&md);
        assert!(matches!(t.blocks[0].kind, BlockKind::Heading { level: l, .. } if l == level));
    }
}

#[test]
fn not_enabled_extensions_stay_text() {
    assert_eq!(
        parse("$x$ H~2~O ^sup^ [[wiki]] # heading {#id}"),
        tree(vec![p("$x$ H~2~O ^sup^ [[wiki]] # heading {#id}")])
    );
}

/// Regression: every text run used to rescan the whole stack of open emphasis, so
/// `*a *a *a … x ***…` was quadratic (400 KB took 6.6 s in a release build). It is
/// linear now; the bound is generous enough for a slow debug build.
#[test]
fn deeply_nested_emphasis_parses_in_linear_time() {
    let n = 100_000;
    let md = format!("{}x{}", "*a ".repeat(n), "*".repeat(n));
    let started = std::time::Instant::now();
    let tree = markdown_to_tree(&md).expect("nested emphasis is valid Markdown");
    let took = started.elapsed();
    assert!(
        took < std::time::Duration::from_secs(5),
        "{n} nested emphases took {took:?}"
    );
    assert_eq!(tree.blocks.len(), 1);
}
