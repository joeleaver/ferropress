//! tree → Markdown: the written form, and what is reported as not expressible.

mod common;

use common::*;
use ferropress_core::BlockKind;
use ferropress_markdown::tree_to_markdown;

fn md(blocks: Vec<ferropress_core::Block>) -> String {
    let rendered = tree_to_markdown(&tree(blocks));
    assert!(rendered.lossless, "{:?}", rendered.dropped);
    rendered.markdown
}

/// Write `blocks`, expecting exactly the `dropped` messages.
fn lossy(blocks: Vec<ferropress_core::Block>, dropped: &[&str]) -> String {
    let rendered = tree_to_markdown(&tree(blocks));
    assert!(!rendered.lossless);
    assert_eq!(rendered.dropped, dropped);
    rendered.markdown
}

#[test]
fn a_typical_post_reads_naturally() {
    let written = md(vec![
        heading(2, vec![text("Getting started")]),
        para(vec![
            text("Install "),
            marked("ferropress", &["bold"]),
            text(" with "),
            marked("cargo install", &["code"]),
            text(", then read "),
            link("the docs", &[], "https://example.com/docs"),
            text("."),
        ]),
        list(
            true,
            vec![
                p("Build it"),
                list(false, vec![p("debug"), p("release")]),
                p("Run it"),
            ],
        ),
        quote(vec![marked("Simple", &["italic"]), text(" is good.")]),
        code(Some("sh"), "cargo run"),
        image(UUID, "Screenshot"),
    ]);
    assert_eq!(
        written,
        format!(
            "## Getting started\n\n\
             Install **ferropress** with `cargo install`, then read [the docs](https://example.com/docs).\n\n\
             1. Build it\n   - debug\n   - release\n2. Run it\n\n\
             > _Simple_ is good.\n\n\
             ```sh\ncargo run\n```\n\n\
             ![Screenshot](/media/{UUID})\n"
        )
    );
}

#[test]
fn hard_breaks_and_escapes_are_written_readably() {
    assert_eq!(
        md(vec![p("line one\nline two"), p("1. not a list, 2 * 3 = 6")]),
        "line one\\\nline two\n\n1\\. not a list, 2 \\* 3 = 6\n"
    );
}

#[test]
fn edge_whitespace_becomes_character_references() {
    assert_eq!(md(vec![p("  indented ")]), "&#32; indented&#32;\n");
    assert_eq!(md(vec![heading(1, vec![text("a\nb")])]), "# a&#10;b\n");
}

#[test]
fn quotes_prefix_every_line() {
    assert_eq!(
        md(vec![quote(vec![text("one\ntwo")]), quote(vec![])]),
        "> one\\\n> two\n\n>\n"
    );
}

#[test]
fn adjacent_lists_alternate_markers() {
    assert_eq!(
        md(vec![
            list(false, vec![p("a")]),
            list(false, vec![p("b")]),
            list(false, vec![p("c")]),
            list(true, vec![p("d")]),
            list(true, vec![p("e")]),
        ]),
        "- a\n\n* b\n\n- c\n\n1. d\n\n1) e\n"
    );
}

#[test]
fn list_only_items_start_the_nested_list_on_the_next_line() {
    assert_eq!(
        md(vec![list(
            false,
            vec![list(false, vec![list(false, vec![para(vec![])])])]
        )]),
        "-\n  -\n    -\n"
    );
}

#[test]
fn a_bare_nested_item_after_a_paragraph_gets_a_blank_line() {
    assert_eq!(
        md(vec![list(
            false,
            vec![p("a"), list(false, vec![para(vec![])])]
        )]),
        "- a\n\n  -\n"
    );
}

#[test]
fn embeds_and_custom_blocks_are_dropped_and_reported() {
    let written = lossy(
        vec![
            p("before"),
            block(
                BlockKind::Embed {
                    provider: "youtube".into(),
                    url: "https://youtu.be/x".into(),
                },
                vec![],
            ),
            block(
                BlockKind::Custom {
                    plugin: "gallery".into(),
                    name: "grid".into(),
                    data: serde_json::json!({"n": 3}),
                },
                vec![],
            ),
            p("after"),
        ],
        &[
            "block 2: an embed block (youtube: https://youtu.be/x) has no Markdown form",
            "block 3: a custom block (`gallery` / `grid`) has no Markdown form",
        ],
    );
    assert_eq!(written, "before\n\nafter\n");
}

#[test]
fn underline_and_unknown_marks_keep_their_text() {
    let written = lossy(
        vec![para(vec![
            marked("under", &["underline"]),
            marked("lined", &["underline", "bold"]),
            marked(" glow", &["highlight"]),
        ])],
        &[
            "block 1: underline formatting (the text is kept)",
            "block 1: the `highlight` mark (the text is kept)",
        ],
    );
    assert_eq!(written, "under**lined** glow\n");
}

#[test]
fn empty_paragraphs_lists_and_bad_images_are_dropped() {
    let written = lossy(
        vec![
            para(vec![]),
            para(vec![text("")]),
            list(false, vec![]),
            image("", "no media"),
            image("../etc/passwd", "bad token"),
            p("kept"),
        ],
        &[
            "block 1: an empty paragraph",
            "block 2: an empty paragraph",
            "block 3: an empty list",
            "block 4: an image without a valid media reference (``)",
            "block 5: an image without a valid media reference (`../etc/passwd`)",
        ],
    );
    assert_eq!(written, "kept\n");
}

#[test]
fn children_of_non_list_blocks_are_reported() {
    let written = lossy(
        vec![block(
            BlockKind::Paragraph {
                runs: vec![text("parent")],
            },
            vec![p("child")],
        )],
        &["block 1: 1 child block(s) of a paragraph block (only lists have children)"],
    );
    assert_eq!(written, "parent\n");
}

#[test]
fn headings_in_lists_and_out_of_range_levels_are_approximated() {
    let written = lossy(
        vec![
            list(false, vec![heading(2, vec![text("as item")])]),
            heading(9, vec![text("deep")]),
            heading(0, vec![text("zero")]),
        ],
        &[
            "block 1 > item 1: a heading inside a list (written as a plain list item)",
            "block 2: heading level 9 (written as level 6)",
            "block 3: heading level 0 (written as level 1)",
        ],
    );
    assert_eq!(written, "- as item\n\n###### deep\n\n# zero\n");
}

#[test]
fn unwritable_list_children_are_reported_with_their_path() {
    let written = lossy(
        vec![list(
            true,
            vec![
                p("a"),
                list(
                    false,
                    vec![block(
                        BlockKind::Embed {
                            provider: "p".into(),
                            url: "u".into(),
                        },
                        vec![],
                    )],
                ),
                p("b"),
            ],
        )],
        &["block 1 > item 2 > item 1: an embed block (p: u) has no Markdown form"],
    );
    assert_eq!(written, "1. a\n2. b\n");
}

#[test]
fn multi_word_languages_keep_the_first_word() {
    let written = lossy(
        vec![code(Some("rust ignore"), "x")],
        &["block 1: the code language `rust ignore` (written as `rust`; a language is one word)"],
    );
    assert_eq!(written, "```rust\nx\n```\n");
}

#[test]
fn line_breaks_inside_inline_code_are_reported() {
    let written = lossy(
        vec![para(vec![marked("a\nb", &["code"])])],
        &[
            "block 1: a line break inside inline code (written as a line break outside the code \
           span)",
        ],
    );
    // A line break with no text beside it is written as a reference.
    assert_eq!(written, "`a`&#10;`b`\n");
    assert_eq!(
        parse(&written),
        tree(vec![para(vec![
            marked("a", &["code"]),
            text("\n"),
            marked("b", &["code"]),
        ])])
    );
}

#[test]
fn nul_and_carriage_returns_in_code_are_reported() {
    lossy(
        vec![para(vec![text("a\0b")])],
        &["block 1: a NUL character (CommonMark reads it as U+FFFD)"],
    );
    lossy(
        vec![code(None, "a\r\nb")],
        &["block 1: a carriage return in code (CommonMark reads it as a line break)"],
    );
}

#[test]
fn a_leading_unmarked_link_whose_code_reads_as_a_definition_is_reported() {
    lossy(
        vec![para(vec![link("key]: value", &["code"], "/x")])],
        &[
            "block 1: it starts with a link whose inline code contains `]:`, which Markdown \
           reads as a link reference definition",
        ],
    );
}

#[test]
fn a_leading_marked_link_is_reordered_instead() {
    let t = tree(vec![para(vec![link(
        "key]: value",
        &["code", "bold"],
        "/x",
    )])]);
    assert_eq!(tree_to_markdown(&t).markdown, "**[`key]: value`](/x)**\n");
    assert_round_trip(&t);
}
