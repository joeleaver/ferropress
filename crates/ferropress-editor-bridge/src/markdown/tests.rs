//! Markdown in and out: what round-trips, what is refused on the way in, and what is
//! reported as left out on the way out.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use serde_json::json;

use super::{MarkdownInError, block_tree_to_markdown, markdown_to_block_tree};

const MEDIA: &str = "0f8c1c9a-1111-4222-8333-444455556666";

fn run(text: &str, marks: &[&str], href: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: href.map(str::to_owned),
        new_window: false,
        color: None,
    }
}

fn t(text: &str) -> InlineRun {
    run(text, &[], None)
}

fn block(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        children,
        style: None,
    }
}

fn para(runs: Vec<InlineRun>) -> Block {
    block(
        BlockKind::Paragraph {
            runs,
            align: None,
            font_size: None,
        },
        Vec::new(),
    )
}

fn p(text: &str) -> Block {
    para(vec![t(text)])
}

fn list(ordered: bool, children: Vec<Block>) -> Block {
    block(BlockKind::List { ordered }, children)
}

fn tree(blocks: Vec<Block>) -> BlockTree {
    BlockTree::from_blocks(blocks)
}

/// Write `tree`, check it is complete, read it back, check it's the same tree, and
/// return the Markdown.
fn round_trip(blocks: Vec<Block>) -> String {
    let tree = tree(blocks);
    let out = block_tree_to_markdown(&tree);
    assert!(out.complete, "{:?}\n{}", out.omits, out.markdown);
    let read =
        markdown_to_block_tree(&out.markdown).unwrap_or_else(|e| panic!("{e}\n{}", out.markdown));
    // The same blocks; runs may split at line breaks (as the editor stores them).
    assert_eq!(
        super::losses::between(&tree, &read),
        Vec::<String>::new(),
        "{}\n{read:?}",
        out.markdown
    );
    out.markdown
}

fn refusal(md: &str) -> String {
    markdown_to_block_tree(md).expect_err(md).to_string()
}

#[test]
fn prose_round_trips() {
    let md = round_trip(vec![
        block(
            BlockKind::Heading {
                level: 2,
                runs: vec![t("A "), run("title", &["italic"], None)],
                align: None,
                font_size: None,
            },
            Vec::new(),
        ),
        para(vec![
            run("Bold", &["bold"], None),
            t(", "),
            run("under", &["underline"], None),
            t(", "),
            run("gone", &["strike"], None),
            t(", "),
            run("x = 1", &["code"], None),
            t(" and "),
            run("a link", &[], Some("https://example.com/a?b=c")),
            t(". Stars *stay* text."),
        ]),
        block(
            BlockKind::Quote {
                runs: vec![t("first line\nsecond line")],
            },
            Vec::new(),
        ),
        block(
            BlockKind::Code {
                language: Some("rust".to_owned()),
                source: "fn main() {\n    let s = \"```\";\n}".to_owned(),
            },
            Vec::new(),
        ),
        block(
            BlockKind::image(MEDIA.to_owned(), "a photo".to_owned()),
            Vec::new(),
        ),
    ]);
    assert!(md.contains("<u>under</u>"), "{md}");
    assert!(md.contains(&format!("![a photo](/media/{MEDIA})")), "{md}");
    // A line break is a Markdown line break, not a character reference.
    assert!(md.contains("> first line\\\n> second line"), "{md}");
    assert!(!md.contains("&#10;"), "{md}");
}

#[test]
fn a_line_break_in_a_paragraph_is_a_markdown_line_break() {
    let md = round_trip(vec![para(vec![
        t("one\ntwo "),
        run("bold\nacross", &["bold"], None),
    ])]);
    assert!(md.starts_with("one\\\ntwo "), "{md}");
}

#[test]
fn nested_lists_nest_under_their_item() {
    let md = round_trip(vec![list(
        false,
        vec![
            p("a"),
            list(true, vec![p("one"), list(false, vec![p("deep")]), p("two")]),
            p("b"),
        ],
    )]);
    // rinch writes a paragraph and the list under it in one item as a loose item;
    // it reads back as the same tree.
    assert_eq!(md, "- a\n\n  1. one\n\n     - deep\n  2. two\n- b");
}

#[test]
fn a_list_that_opens_with_a_nested_list_round_trips() {
    for ordered in [false, true] {
        round_trip(vec![list(ordered, vec![list(false, vec![p("x")]), p("y")])]);
    }
}

/// The editor's empty list item (Enter on an empty line of a list) keeps its place.
#[test]
fn an_empty_list_item_round_trips() {
    round_trip(vec![list(false, vec![p("a"), para(Vec::new()), p("b")])]);
    round_trip(vec![list(true, vec![p(""), list(false, vec![p("x")])])]);
}

#[test]
fn embeds_and_plugin_blocks_round_trip_as_fenced_json() {
    let md = round_trip(vec![
        block(
            BlockKind::Embed {
                provider: "youtube".to_owned(),
                url: "https://youtu.be/x".to_owned(),
            },
            Vec::new(),
        ),
        block(
            BlockKind::Custom {
                plugin: "gallery".to_owned(),
                name: "grid".to_owned(),
                data: json!({"columns": 3}),
            },
            Vec::new(),
        ),
    ]);
    assert!(md.starts_with("```fp:embed\n"), "{md}");
}

#[test]
fn an_empty_body_is_empty_markdown() {
    let out = block_tree_to_markdown(&tree(Vec::new()));
    assert_eq!(out.markdown, "");
}

#[test]
fn what_rinch_refuses_names_its_line() {
    let e = refusal("fine\n\n<div>raw</div>\n");
    assert!(e.starts_with("line 3: HTML block is not supported"), "{e}");
    let e = refusal("see[^1]\n\n[^1]: a note\n");
    assert!(e.starts_with("line 1: footnote"), "{e}");
    let e = refusal("[x](javascript:alert(1))\n");
    assert!(e.starts_with("line 1: unsafe link"), "{e}");
}

#[test]
fn what_a_block_tree_cant_hold_is_refused_not_dropped() {
    for (md, at, what) in [
        ("| a | b |\n|---|---|\n| 1 | 2 |\n", "block 1", "a table"),
        ("- [ ] todo\n", "block 1", "a task list"),
        ("x <mark>hi</mark>\n", "block 1", "`highlight` formatting"),
        (
            "x <span style=\"color:Red\">hi</span>\n",
            "block 1",
            "a text colour that is neither",
        ),
        ("H<sub>2</sub>O\n", "block 1", "`subscript` formatting"),
        ("[a](https://e.com \"title\")\n", "block 1", "a link title"),
        (
            "- one\n\n  two\n",
            "block 1 > item 1",
            "a list item of more than one block",
        ),
        (
            "> one\n>\n> two\n",
            "block 1",
            "a quote of more than one paragraph",
        ),
        (
            &format!("text ![a](/media/{MEDIA}) more\n"),
            "block 1",
            "an image inside text",
        ),
        (
            "![a](https://elsewhere.example/a.png)\n",
            "block 1",
            "an image that isn't an uploaded Media file",
        ),
        (
            "3. three\n4. four\n",
            "block 1",
            "a numbered list that doesn't start at 1",
        ),
    ] {
        match markdown_to_block_tree(md) {
            Err(MarkdownInError::Unkept {
                at: got_at,
                what: got,
            }) => {
                assert_eq!(got_at, at, "{md}");
                assert!(got.starts_with(what), "{md}: {got}");
            }
            other => panic!("{md}: {other:?}"),
        }
    }
}

#[test]
fn an_embed_written_as_fenced_json_is_an_embed() {
    let read = markdown_to_block_tree(
        "```fp:embed\n{\"provider\":\"vimeo\",\"url\":\"https://vimeo.com/1\"}\n```\n",
    )
    .expect("valid");
    assert_eq!(
        read.blocks[0].kind,
        BlockKind::Embed {
            provider: "vimeo".to_owned(),
            url: "https://vimeo.com/1".to_owned()
        }
    );
}

#[test]
fn what_markdown_leaves_out_is_named_by_block() {
    let out = block_tree_to_markdown(&tree(vec![
        p("kept"),
        para(Vec::new()),
        p("  leading spaces"),
        para(vec![run("x", &["sparkle"], None)]),
        block(
            BlockKind::Heading {
                level: 9,
                runs: vec![t("deep")],
                align: None,
                font_size: None,
            },
            Vec::new(),
        ),
        list(false, vec![p("fine"), p(" spaced"), p("after")]),
        list(true, Vec::new()),
        block(
            BlockKind::image("not-a-token".to_owned(), String::new()),
            Vec::new(),
        ),
        block(
            BlockKind::Paragraph {
                runs: vec![t("parent")],
                align: None,
                font_size: None,
            },
            vec![p("child")],
        ),
        p("still lined up"),
    ]));
    assert!(!out.complete);
    let starts: Vec<&str> = out
        .omits
        .iter()
        .map(|o| o.split(';').next().unwrap_or_default())
        .collect();
    assert_eq!(
        starts,
        [
            "block 2: an empty paragraph",
            "block 3: text Markdown can't keep exactly as it is (spaces at the start or end \
             of a line, for example)",
            "block 4: the `sparkle` formatting (the text is kept)",
            "block 5: heading level 9 (Markdown has levels 1 to 6)",
            "block 6 > item 2: text Markdown can't keep exactly as it is (spaces at the start \
             or end of a line, for example)",
            "block 7: an empty list",
            "block 8: an image without a valid media reference (`not-a-token`)",
            "block 9: 1 block(s) under a paragraph (only lists hold blocks)",
        ]
    );
    assert!(
        out.omits
            .iter()
            .all(|o| o.ends_with("; edit it through the block JSON"))
    );
}

#[test]
fn mark_aliases_are_not_losses() {
    let out = block_tree_to_markdown(&tree(vec![para(vec![
        run("a", &["strong"], None),
        run("b", &["em", "strikethrough"], None),
    ])]));
    assert!(out.complete, "{:?}", out.omits);
}

#[test]
fn a_hand_written_embed_is_read_whatever_its_spacing_and_key_order() {
    let read = markdown_to_block_tree(
        "```fp:embed\n{\n  \"url\": \"https://vimeo.com/1\",\n  \"provider\": \"vimeo\"\n}\n```\n\n\
         ```fp:custom\n{ \"data\": {\"b\": 1, \"a\": [2]}, \"name\": \"grid\", \"plugin\": \"gallery\" }\n```\n",
    )
    .expect("valid");
    assert_eq!(
        read.blocks[0].kind,
        BlockKind::Embed {
            provider: "vimeo".to_owned(),
            url: "https://vimeo.com/1".to_owned()
        }
    );
    assert_eq!(
        read.blocks[1].kind,
        BlockKind::Custom {
            plugin: "gallery".to_owned(),
            name: "grid".to_owned(),
            data: json!({"a": [2], "b": 1}),
        }
    );
}

#[test]
fn an_embed_fence_that_isnt_an_embed_is_refused_with_its_shape() {
    for (md, at, shape) in [
        // A key the block has no place for would be dropped.
        (
            "```fp:embed\n{\"provider\":\"x\",\"url\":\"https://e.com\",\"width\":3}\n```\n",
            "block 1",
            "{\"provider\": \"…\", \"url\": \"…\"}",
        ),
        // Not JSON, or the wrong types: it would be kept as code, not as an embed.
        (
            "ok\n\n```fp:embed\n{provider: x}\n```\n",
            "block 2",
            "{\"provider\"",
        ),
        // A key twice, or digits a number can't hold, would lose what was written.
        (
            "```fp:embed\n{\"provider\":\"a\",\"url\":\"https://e.com\",\"provider\":\"b\"}\n```\n",
            "block 1",
            "{\"provider\"",
        ),
        (
            "- x\n- ```fp:custom\n  {\"plugin\":\"g\",\"name\":\"n\",\"data\":{\"k\":1,\"k\":2}}\n  ```\n",
            "block 1 > item 2",
            "{\"plugin\"",
        ),
        (
            "```fp:custom\n{\"plugin\":\"g\",\"name\":\"n\",\"data\":12345678901234567890123}\n```\n",
            "block 1",
            "{\"plugin\"",
        ),
        (
            "```fp:custom\n{\"plugin\":\"g\",\"name\":\"n\",\"data\":0.10000000000000000000001}\n```\n",
            "block 1",
            "{\"plugin\"",
        ),
        (
            "```fp:custom\n{\"plugin\":\"g\",\"name\":7}\n```\n",
            "block 1",
            "{\"plugin\": \"…\", \"name\": \"…\", \"data\": …}",
        ),
    ] {
        match markdown_to_block_tree(md) {
            Err(MarkdownInError::Unkept { at: got_at, what }) => {
                assert_eq!(got_at, at, "{md}");
                assert!(what.contains(shape), "{md}: {what}");
            }
            other => panic!("{md}: {other:?}"),
        }
    }
}

#[test]
fn a_code_block_in_an_embed_language_is_reported() {
    let out = block_tree_to_markdown(&tree(vec![block(
        BlockKind::Code {
            language: Some("fp:embed".to_owned()),
            source: "not json".to_owned(),
        },
        Vec::new(),
    )]));
    assert!(!out.complete);
    assert!(
        out.omits[0].starts_with("block 1: a code block in the `fp:embed` language"),
        "{:?}",
        out.omits
    );
}

#[test]
fn blocks_read_back_after_the_last_one_are_reported() {
    use super::losses::between;
    let more = "it reads back from Markdown as more blocks than it is";
    let got = between(&tree(vec![p("a")]), &tree(vec![p("a"), p("b")]));
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].starts_with(&format!("block 1: {more}")), "{got:?}");

    let got = between(
        &tree(vec![list(false, vec![p("x")])]),
        &tree(vec![list(false, vec![p("x"), p("y")])]),
    );
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].starts_with(&format!("block 1 > item 1: {more}")),
        "{got:?}"
    );

    let got = between(&tree(Vec::new()), &tree(vec![p("b")]));
    assert!(
        got[0].starts_with(&format!("the whole body: {more}")),
        "{got:?}"
    );
}

/// Floats serde_json can't read back exactly without `float_roundtrip`.
#[test]
fn plugin_data_floats_round_trip_exactly() {
    round_trip(vec![block(
        BlockKind::Custom {
            plugin: "chart".to_owned(),
            name: "points".to_owned(),
            data: json!([1.5e-300, 1.0715660391465826e-75, 0.1, 1e300, 5e-324]),
        },
        Vec::new(),
    )]);
}

#[test]
fn a_separator_is_a_markdown_rule() {
    let md = round_trip(vec![
        p("a"),
        block(BlockKind::Separator {}, Vec::new()),
        p("b"),
    ]);
    assert_eq!(md, "a\n\n---\n\nb");
    let read = markdown_to_block_tree("a\n\n***\n\nb\n").unwrap();
    assert_eq!(read.blocks[1].kind, BlockKind::Separator {});
}

#[test]
fn a_plain_image_with_a_width_and_a_figure_and_gallery_are_named_as_omitted() {
    let mut figure = BlockKind::image(MEDIA, "alt");
    if let BlockKind::Image {
        caption,
        align,
        href,
        ..
    } = &mut figure
    {
        *caption = vec![t("A caption")];
        *align = Some("right".to_owned());
        *href = Some("https://example.com/".to_owned());
    }
    let mut sized = BlockKind::image(MEDIA, "sized");
    if let BlockKind::Image { width, .. } = &mut sized {
        *width = Some(320);
    }
    let out = block_tree_to_markdown(&tree(vec![
        block(figure, Vec::new()),
        block(sized, Vec::new()),
        block(
            BlockKind::Gallery {
                columns: Some(2),
                enlarge: false,
            },
            vec![
                block(BlockKind::image(MEDIA, "one"), Vec::new()),
                block(BlockKind::image(MEDIA, "two"), Vec::new()),
            ],
        ),
        p("after"),
    ]));
    // The pictures themselves are still written, one by one.
    assert_eq!(
        out.markdown.matches(&format!("](/media/{MEDIA})")).count(),
        4,
        "{}",
        out.markdown
    );
    let starts: Vec<&str> = out
        .omits
        .iter()
        .map(|o| o.split(';').next().unwrap_or_default())
        .collect();
    assert_eq!(
        starts,
        [
            "block 1: the image's caption, alignment, link (Markdown has a plain image only)",
            "block 2: the image's width (Markdown has a plain image only)",
            "block 3: a gallery (Markdown has plain images only: its images are written one \
             by one, without their captions, alignments and links)",
        ],
        "{:?}",
        out.omits
    );
}

#[test]
fn a_blocks_theme_style_is_named_as_omitted() {
    let mut image = block(BlockKind::image(MEDIA, "alt"), Vec::new());
    image.style = Some("rounded".to_owned());
    let out = block_tree_to_markdown(&tree(vec![image, p("after")]));
    assert_eq!(
        out.omits,
        [
            "block 1: the image's style (Markdown has a plain image only); edit it through the \
          block JSON"
        ],
        "{:?}",
        out.omits
    );
}
