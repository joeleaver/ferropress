//! Markdown the block model cannot hold is an error naming the construct and its
//! position, never a silent drop.

mod common;

use common::UUID;
use ferropress_markdown::{MAX_LIST_DEPTH, MarkdownError, markdown_to_tree};

fn error(md: &str) -> MarkdownError {
    match markdown_to_tree(md) {
        Ok(tree) => panic!("{md:?} parsed, expected an error: {tree:?}"),
        Err(e) => e,
    }
}

/// Assert `md` fails at `line` with a message containing `needle`.
fn assert_error(md: &str, line: usize, needle: &str) {
    let e = error(md);
    assert_eq!(e.line, line, "{md:?}: {e}");
    assert!(
        e.message.contains(needle),
        "{md:?}: message {:?} lacks {needle:?}",
        e.message
    );
}

#[test]
fn display_includes_the_position() {
    let e = error("ok\n\n  <div>x</div>\n");
    assert_eq!((e.line, e.column), (3, 3));
    assert!(e.to_string().starts_with("line 3, column 3: raw HTML"));
}

#[test]
fn raw_html_is_rejected() {
    assert_error("<div>\nhi\n</div>\n", 1, "raw HTML");
    assert_error("text <b>bold</b>", 1, "raw HTML (`<b>`)");
    assert_error("a\n\n<!-- comment -->\n", 3, "raw HTML");
    assert_error("- item <span>x</span>\n", 1, "raw HTML");
    assert_error("> quote <br>\n", 1, "raw HTML");
}

#[test]
fn tables_are_rejected() {
    assert_error("intro\n\n| a | b |\n|---|---|\n| 1 | 2 |\n", 3, "tables");
}

#[test]
fn footnotes_are_rejected() {
    assert_error("text[^1]\n\n[^1]: note\n", 1, "footnotes");
    assert_error("[^1]: only a definition\n", 1, "footnotes");
}

#[test]
fn task_lists_are_rejected() {
    assert_error("- [ ] todo\n- [x] done\n", 1, "task-list");
    assert_error("- [x] loose\n\n- [ ] list\n", 1, "task-list");
}

#[test]
fn thematic_breaks_are_rejected() {
    assert_error("a\n\n---\n\nb\n", 3, "horizontal rules");
    assert_error("***\n", 1, "horizontal rules");
    assert_error("- a\n\n  ___\n", 3, "horizontal rules");
}

#[test]
fn headings_in_lists_and_quotes_are_rejected() {
    assert_error("- # heading\n", 1, "heading inside a list item");
    assert_error("- a\n\n  ## heading\n", 3, "heading inside a list item");
    assert_error("> # heading\n", 1, "heading inside a blockquote");
}

#[test]
fn non_paragraphs_in_quotes_are_rejected() {
    assert_error("> - list\n", 1, "a list inside a blockquote");
    assert_error(
        "> ```\n> code\n> ```\n",
        1,
        "a code block inside a blockquote",
    );
    assert_error("> > nested\n", 1, "a blockquote inside a blockquote");
}

#[test]
fn ordered_lists_must_start_at_one() {
    assert_error("3. three\n4. four\n", 1, "starts at 3");
    assert_error("0. zero\n", 1, "starts at 0");
    // (Without the blank line, `2.` cannot interrupt the paragraph: it is text.)
    assert_error("- a\n\n  2. nested\n", 3, "starts at 2");
}

#[test]
fn list_items_with_more_than_one_block_are_rejected() {
    let shape = "a list item can hold one paragraph";
    assert_error("- para one\n\n  para two\n", 1, shape);
    assert_error("- a\n  - nested\n\n  after nested\n", 1, shape);
    assert_error("- > q1\n  >\n  > q2\n", 1, shape);
    assert_error("- ```\n  x\n  ```\n  text after code\n", 1, shape);
    assert_error("- a\n\n  1. one\n\n  - other kind\n", 1, shape);
}

#[test]
fn images_must_be_alone_in_their_paragraph() {
    let alone = "must be in a paragraph of its own";
    let img = format!("![a](/media/{UUID})");
    assert_error(&format!("text {img}\n"), 1, alone);
    assert_error(&format!("{img} text\n"), 1, alone);
    assert_error(&format!("{img}\n{img}\n"), 1, alone);
    assert_error(&format!("{img}{img}\n"), 1, alone);
    assert_error(&format!("- x {img}\n"), 1, alone);
}

#[test]
fn images_inside_other_constructs_are_rejected() {
    let img = format!("![a](/media/{UUID})");
    assert_error(&format!("# {img}\n"), 1, "inside a heading");
    assert_error(&format!("> {img}\n"), 1, "inside a blockquote");
    assert_error(&format!("[{img}](/x)\n"), 1, "inside a link or emphasis");
    assert_error(&format!("*{img}*\n"), 1, "inside a link or emphasis");
}

#[test]
fn non_media_image_urls_are_rejected_with_upload_advice() {
    for url in [
        "https://example.com/cat.png",
        "/media/",
        "/media/not_a_token!",
        "/media/abc/cat.png",
        "cat.png",
        "",
    ] {
        let e = error(&format!("![cat]({url})\n"));
        assert!(
            e.message.contains("upload the image as media first")
                && e.message.contains("/media/<uuid>"),
            "{url}: {}",
            e.message
        );
    }
}

#[test]
fn titles_are_rejected() {
    assert_error("[a](/x \"title\")\n", 1, "link titles");
    assert_error(&format!("![a](/media/{UUID} 'title')\n"), 1, "image titles");
}

#[test]
fn errors_point_at_later_lines() {
    assert_error("# Title\n\nFine.\n\n- ok\n- [ ] task\n", 6, "task-list");
    let e = error("para\n\nmore text <em>x</em>\n");
    assert_eq!((e.line, e.column), (3, 11));
}

/// `levels` lists, each nested in the last item of the one before, one per line.
fn nested_list(levels: usize) -> String {
    (0..levels)
        .map(|level| format!("{}- level {level}\n", "  ".repeat(level)))
        .collect()
}

#[test]
fn lists_nest_up_to_the_limit() {
    assert!(markdown_to_tree(&nested_list(MAX_LIST_DEPTH)).is_ok());
    // The first list too deep is named on its own line.
    assert_error(
        &nested_list(MAX_LIST_DEPTH + 1),
        MAX_LIST_DEPTH + 1,
        "lists nest at most",
    );
}

/// Regression: `- - - - … x` nests a list per two bytes, and the walk recursing once
/// per level used to overflow the stack and abort the process. It must refuse, on a
/// thread with tokio's default 2 MiB worker stack.
#[test]
fn a_hostile_nesting_is_refused_not_a_stack_overflow() {
    let md = format!("{}x", "- ".repeat(10_000));
    let refused = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || markdown_to_tree(&md).map(|_| ()).map_err(|e| e.to_string()))
        .unwrap()
        .join()
        .expect("the parser must not crash");
    let message = refused.expect_err("10,000 levels must be refused");
    assert!(message.contains("lists nest at most"), "{message}");
}
