//! What texturize leaves alone, plain-text mode, and the [`Typography`] switch.
//! Expected outputs were checked against WordPress's `wptexturize` like the corpus's.

use super::{Typography, texturize_html, texturize_text};

#[test]
fn as_typed_changes_nothing() {
    let typed = "<p>\"It's\" -- fine...</p>";
    assert_eq!(Typography::AsTyped.html(typed), typed);
    assert_eq!(Typography::AsTyped.text(typed), typed);
    assert_eq!(Typography::texturized_if(false), Typography::AsTyped);
    assert_eq!(
        Typography::texturized_if(true).html("\"x\""),
        "\u{201c}x\u{201d}"
    );
}

#[test]
fn tags_and_their_attributes_are_left_byte_for_byte() {
    let html = "<img alt=\"It's 5'10&quot;\" src=\"/a--b...jpg\"><a href=\"x\" data-x='--'>-</a>";
    assert_eq!(
        texturize_html(html),
        "<img alt=\"It's 5'10&quot;\" src=\"/a--b...jpg\"><a href=\"x\" data-x='--'>\u{2013}</a>"
    );
}

#[test]
fn a_comment_runs_to_its_first_end_and_may_share_the_opening_dashes() {
    assert_eq!(texturize_html("<!-->'a'"), "<!-->\u{2018}a\u{2019}");
    assert_eq!(texturize_html("<!-- 'a' -- 'b'"), "<!-- 'a' -- 'b'");
}

#[test]
fn a_tag_left_open_runs_to_the_end() {
    assert_eq!(
        texturize_html("\"a\" <b \"c\""),
        "\u{201c}a\u{201d} <b \"c\""
    );
}

#[test]
fn only_lowercase_names_leave_their_text_as_typed() {
    // WordPress matches element names as written.
    assert_eq!(
        texturize_html("<CODE>\"x\"</CODE>"),
        "<CODE>\u{201c}x\u{201d}</CODE>"
    );
    assert_eq!(
        texturize_html("<codex>\"x\"</codex>"),
        "<codex>\u{201c}x\u{201d}</codex>"
    );
}

#[test]
fn a_stray_closing_tag_with_nothing_open_changes_nothing() {
    assert_eq!(texturize_html("</pre>\"x\""), "</pre>\u{201c}x\u{201d}");
}

#[test]
fn non_ascii_text_around_quotes() {
    assert_eq!(
        texturize_html("café's \"naïve\" — ok"),
        "café\u{2019}s \u{201c}naïve\u{201d} — ok"
    );
}

#[test]
fn plain_text_is_curled_as_its_escaped_form_would_be() {
    // A title holds no tags: `<` is text, and counts as `&lt;` does in HTML.
    assert_eq!(texturize_text("a <'b'> c"), "a <\u{2018}b\u{2019}> c");
    // Nor is a tag name a tag: its text is curled, and a quote after `>` does not open.
    assert_eq!(
        texturize_text("<code>\"x\"</code>"),
        "<code>\u{201d}x\u{201d}</code>"
    );
    assert_eq!(
        texturize_text("Rock 'n' Roll -- the '60s & \"more\"..."),
        "Rock \u{2018}n\u{2019} Roll \u{2014} the \u{2019}60s & \u{201c}more\u{201d}\u{2026}"
    );
}

#[test]
fn a_no_break_space_counts_as_a_space_as_character_or_entity() {
    assert_eq!(texturize_text("a\u{a0}'b'"), "a\u{a0}\u{2018}b\u{2019}");
    assert_eq!(texturize_html("a&nbsp;--&nbsp;b"), "a&nbsp;\u{2014}&nbsp;b");
}

#[test]
fn text_with_nothing_to_curl_is_returned_as_is() {
    let html = "<p>Nothing here to change, really</p>";
    assert_eq!(texturize_html(html), html);
    assert_eq!(texturize_text("Plain"), "Plain");
    assert_eq!(texturize_text(""), "");
    assert_eq!(texturize_html(""), "");
}
