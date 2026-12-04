//! tree → Markdown → tree gives back the (normalized) tree, for hand-built trees
//! aimed at each escaping and layout rule and for many generated ones.

mod common;

use common::*;

/// 4000 generated trees by default; `FP_MARKDOWN_CASES` and `FP_MARKDOWN_SEED`
/// run a longer or different sweep locally.
#[test]
fn generated_trees_round_trip() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let mut rng = Rng::new(env("FP_MARKDOWN_SEED", 0x5eed_f00d));
    for _ in 0..env("FP_MARKDOWN_CASES", 4000) {
        let t = gen_tree(&mut rng);
        // The one shape Markdown cannot write (a paragraph opening with an
        // unmarked link whose code holds `]:`) is reported, never silently wrong.
        let rendered = ferropress_markdown::tree_to_markdown(&t);
        if !rendered.lossless
            && rendered
                .dropped
                .iter()
                .all(|d| d.contains("link reference definition"))
        {
            continue;
        }
        assert_round_trip(&t);
    }
}

#[test]
fn empty_tree_round_trips_to_empty_markdown() {
    let t = tree(vec![]);
    assert_eq!(ferropress_markdown::tree_to_markdown(&t).markdown, "");
    assert_round_trip(&t);
}

#[test]
fn every_block_kind_round_trips() {
    assert_round_trip(&tree(vec![
        heading(1, vec![text("Title")]),
        heading(6, vec![text("Small")]),
        p("Plain paragraph."),
        quote(vec![text("Quoted words")]),
        quote(vec![]),
        code(Some("rust"), "fn main() {}\n"),
        code(None, ""),
        image(UUID, "a cat"),
        image(UUID, ""),
        list(false, vec![p("one"), p("two")]),
        list(true, vec![p("first"), p("second")]),
    ]));
}

#[test]
fn inline_marks_and_links_round_trip() {
    assert_round_trip(&tree(vec![para(vec![
        text("plain "),
        marked("bold", &["bold"]),
        text(" "),
        marked("italic", &["italic"]),
        text(" "),
        marked("both", &["bold", "italic"]),
        text(" "),
        marked("gone", &["strike"]),
        text(" "),
        marked("x = 1", &["code"]),
        text(" "),
        link("site", &[], "https://example.com"),
        text(" "),
        link("bold link", &["bold"], "https://example.com/b"),
        text("."),
    ])]));
}

#[test]
fn intraword_and_adjacent_marks_round_trip() {
    assert_round_trip(&tree(vec![para(vec![
        text("un"),
        marked("frigging", &["italic"]),
        text("believable "),
        marked("a", &["bold"]),
        marked("b", &["italic"]),
        marked("c", &["bold", "italic"]),
        marked("d", &["strike", "italic"]),
        marked("e", &["code", "bold"]),
        marked("f", &["code"]),
        link("g", &[], "u1"),
        link("h", &[], "u2"),
        link("i", &["bold"], "u2"),
    ])]));
}

#[test]
fn whitespace_at_mark_edges_round_trips() {
    assert_round_trip(&tree(vec![para(vec![
        text("x"),
        marked(" spaced ", &["bold"]),
        text("y"),
        marked("\nbreak\n", &["italic"]),
        text("z"),
        marked("*", &["strike"]),
        text("w"),
    ])]));
}

#[test]
fn markdown_syntax_in_text_is_escaped() {
    for t in [
        "# not a heading",
        "> not a quote",
        "- not a list",
        "+ not a list",
        "* not a list",
        "1. not a list",
        "2) not a list",
        "123456789. not a list",
        "---",
        "***",
        "___",
        "===",
        "```",
        "~~~",
        "    not code",
        "\tnot code",
        "<div>not html</div>",
        "<https://not.a.link>",
        "[not](a link)",
        "![not](an image)",
        "[^not a footnote]",
        "| not | a table |",
        "&amp; &#65; &copy",
        "trailing #",
        "back\\slash at end\\",
        "a  \nhard-looking break",
        "   ",
        "\n",
        "\n\nleading breaks",
        "trailing breaks\n\n",
        "*emph* _emph_ **strong** ~~strike~~ `code`",
        "Wow!",
        "[x]: /not-a-definition",
        "- [ ] not a task",
        "\u{0}nul is lossy, so excluded below",
    ] {
        if t.contains('\0') {
            continue;
        }
        assert_round_trip(&tree(vec![p(t)]));
        assert_round_trip(&tree(vec![heading(2, vec![text(t)])]));
        assert_round_trip(&tree(vec![quote(vec![text(t)])]));
        assert_round_trip(&tree(vec![list(false, vec![p(t)])]));
        assert_round_trip(&tree(vec![image(UUID, t)]));
    }
}

#[test]
fn text_before_a_link_ending_in_bang_is_not_an_image() {
    assert_round_trip(&tree(vec![para(vec![
        text("Wow!"),
        link("link", &[], "https://example.com"),
    ])]));
}

#[test]
fn unusual_hrefs_round_trip() {
    for href in [
        "",
        "a b",
        "(x)",
        "<y>",
        "a\\b",
        "&amp;",
        "q?a=1&b=2",
        "line\nbreak",
        "tab\there",
        "日本",
    ] {
        assert_round_trip(&tree(vec![para(vec![link("t", &[], href)])]));
    }
}

#[test]
fn code_spans_with_backticks_and_spaces_round_trip() {
    for t in ["`", "``", "a`b", "`a`", " a ", " ", "  ", " a", "a ", "```"] {
        assert_round_trip(&tree(vec![para(vec![marked(t, &["code"])])]));
        assert_round_trip(&tree(vec![para(vec![
            text("x"),
            marked(t, &["code", "bold"]),
            text("y"),
        ])]));
    }
}

#[test]
fn code_blocks_with_fences_inside_round_trip() {
    assert_round_trip(&tree(vec![
        code(Some("md"), "```\ninner\n```"),
        code(Some("a`b"), "~~~\n```"),
        code(None, "\n\nblank lines\n\n"),
        code(Some("x\\y"), "    indented"),
        code(Some(""), "language Some(\"\") is None"),
    ]));
}

#[test]
fn adjacent_lists_of_the_same_kind_stay_apart() {
    assert_round_trip(&tree(vec![
        list(false, vec![p("a")]),
        list(false, vec![p("b")]),
        list(false, vec![p("c")]),
        list(true, vec![p("d")]),
        list(true, vec![p("e")]),
    ]));
}

#[test]
fn nested_lists_round_trip() {
    assert_round_trip(&tree(vec![list(
        false,
        vec![
            p("a"),
            list(true, vec![p("a1"), p("a2"), list(false, vec![p("deep")])]),
            p("b"),
            list(false, vec![p("b1")]),
            list(true, vec![p("second nested list")]),
            list(false, vec![list(false, vec![list(false, vec![p("")])])]),
            para(vec![]),
            list(false, vec![para(vec![]), p("x")]),
            para(vec![]),
        ],
    )]));
}

#[test]
fn list_items_hold_every_allowed_block() {
    assert_round_trip(&tree(vec![list(
        true,
        vec![
            code(Some("sh"), "echo hi\n\necho there"),
            list(false, vec![p("under code")]),
            image(UUID, "pic"),
            list(false, vec![para(vec![])]),
            quote(vec![text("quoted\nlines")]),
            list(false, vec![p("under quote")]),
            quote(vec![]),
            p("ten"),
            p("eleven"),
        ],
    )]));
}

#[test]
fn long_ordered_lists_keep_continuation_indent() {
    let items = (0..12)
        .map(|i| {
            if i == 10 {
                list(false, vec![p("nested under 10")])
            } else {
                para(vec![text(&format!("item {i}\nsecond line"))])
            }
        })
        .collect();
    assert_round_trip(&tree(vec![list(true, items)]));
}

#[test]
fn aliases_and_duplicates_normalize() {
    let t = tree(vec![para(vec![
        marked("a", &["strong", "bold"]),
        marked("b", &["em"]),
        marked("c", &["strikethrough", "italic"]),
        marked("", &["bold"]),
    ])]);
    assert_round_trip(&t);
    let back = parse(&ferropress_markdown::tree_to_markdown(&t).markdown);
    assert_eq!(
        back,
        tree(vec![para(vec![
            marked("a", &["bold"]),
            marked("b", &["italic"]),
            marked("c", &["italic", "strike"]),
        ])])
    );
}
