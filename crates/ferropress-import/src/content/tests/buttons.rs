//! `core/buttons` and `core/button`, and the same markup met in HTML → button blocks
//! (a group of several → a layout of `auto` cells), on markup as the block editor
//! saves it.

use super::*;
use ferropress_core::LAYOUT_DEPTH_MAX;

/// A button's label, link, alignment and new-window flag.
fn button(b: &Block) -> (&str, &str, Option<&str>, bool) {
    let BlockKind::Button {
        label,
        href,
        align,
        new_window,
    } = &b.kind
    else {
        panic!("not a button: {b:#?}")
    };
    (label, href, align.as_deref(), *new_window)
}

#[test]
fn a_lone_button_takes_its_groups_justification_as_its_alignment() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:buttons {"layout":{"type":"flex","justifyContent":"center"}} -->
<div class="wp-block-buttons"><!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link wp-element-button" href="https://www.example.org/about/">Read   about
 us</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;
    let out = fx.convert_str(body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    assert_eq!(kinds(&out.tree.blocks), ["button"]);
    // A link to an imported page is rewritten to its new path.
    assert_eq!(
        button(&out.tree.blocks[0]),
        ("Read about us", "/about", Some("center"), false)
    );
}

#[test]
fn several_buttons_side_by_side_are_a_layout_of_auto_cells() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:buttons {"layout":{"type":"flex","justifyContent":"space-between"}} -->
<div class="wp-block-buttons"><!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link wp-element-button" href="/plan/">Book</a></div>
<!-- /wp:button -->

<!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link wp-element-button" href="https://maps.example.com/" target="_blank" rel="noreferrer noopener">Map</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;
    let out = fx.convert_str(body, 1);
    // The map's `noreferrer` has no place in a button, and nothing else is lost.
    let codes: Vec<_> = out.issues.iter().map(|i| i.code).collect();
    assert_eq!(codes, ["link_rel_dropped"], "{:#?}", out.issues);
    let row = &out.tree.blocks[0];
    assert_eq!(kinds(&out.tree.blocks), ["layout"]);
    let BlockKind::Layout {
        justify,
        align,
        wrap,
        stack,
        ..
    } = &row.kind
    else {
        unreachable!()
    };
    assert_eq!(
        (
            justify.as_deref(),
            align.as_deref(),
            *wrap,
            stack.as_deref()
        ),
        (Some("space-between"), Some("center"), true, Some("never"))
    );
    assert_eq!(kinds(&row.children), ["cell", "cell"]);
    for cell in &row.children {
        let BlockKind::Cell { size, .. } = &cell.kind else {
            unreachable!()
        };
        assert_eq!(size.as_deref(), Some("auto"));
    }
    assert_eq!(
        button(&row.children[0].children[0]),
        ("Book", "/plan/", None, false)
    );
    assert_eq!(
        button(&row.children[1].children[0]),
        ("Map", "https://maps.example.com/", None, true)
    );
}

#[test]
fn a_vertical_group_is_its_buttons_one_above_another() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:buttons {"layout":{"type":"flex","orientation":"vertical","justifyContent":"right"}} -->
<div class="wp-block-buttons"><!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link" href="/a">A</a></div>
<!-- /wp:button -->
<!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link" href="/b">B</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;
    let out = fx.convert_str(body, 1);
    assert_eq!(kinds(&out.tree.blocks), ["button", "button"]);
    assert_eq!(
        button(&out.tree.blocks[1]),
        ("B", "/b", Some("right"), false)
    );
}

#[test]
fn an_older_groups_justification_comes_from_its_attribute_or_classes() {
    let fx = Fixture::new();
    let attr = r#"<!-- wp:buttons {"contentJustification":"right"} -->
<div class="wp-block-buttons is-content-justification-right"><!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link" href="/a">A</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;
    let out = fx.convert_str(attr, 1);
    assert_eq!(button(&out.tree.blocks[0]).2, Some("right"));
    // The same markup in a Custom HTML block, or pasted into a classic post.
    let html = r#"<div class="wp-block-buttons is-content-justification-center">
<div class="wp-block-button"><a class="wp-block-button__link" href="/a">A</a></div>
</div>
<p>After.</p>"#;
    let out = fx.convert_str(html, 1);
    assert_eq!(kinds(&out.tree.blocks), ["button", "p"]);
    assert_eq!(
        button(&out.tree.blocks[0]),
        ("A", "/a", Some("center"), false)
    );
}

#[test]
fn a_button_from_before_groups_keeps_its_own_alignment() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:button {"align":"center"} -->
<div class="wp-block-button aligncenter"><a class="wp-block-button__link" href="https://elsewhere.example.com/x">Go</a></div>
<!-- /wp:button -->"#;
    let out = fx.convert_str(body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    assert_eq!(
        button(&out.tree.blocks[0]),
        (
            "Go",
            "https://elsewhere.example.com/x",
            Some("center"),
            false
        )
    );
}

#[test]
fn a_buttons_own_look_is_reported_and_the_button_kept() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:buttons -->
<div class="wp-block-buttons"><!-- wp:button {"backgroundColor":"vivid-red","width":50,"className":"is-style-outline"} -->
<div class="wp-block-button has-custom-width wp-block-button__width-50 is-style-outline"><a class="wp-block-button__link has-vivid-red-background-color has-background" href="/a">A</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;
    let out = fx.convert_str(body, 1);
    // Its colours and width, then its block style (the theme declares no `outline`).
    assert_eq!(codes(&out), ["style_dropped", "style_dropped"]);
    assert!(out.issues[0].message.contains("colours or width"));
    assert!(
        out.issues[1]
            .message
            .contains("its block style \"outline\"")
    );
    assert_eq!(button(&out.tree.blocks[0]), ("A", "/a", None, false));
}

#[test]
fn a_button_with_no_usable_link_is_kept_as_its_label() {
    let fx = Fixture::new();
    for link in [
        r#"<a class="wp-block-button__link">Soon</a>"#,
        r#"<a class="wp-block-button__link" href="javascript:void(0)">Soon</a>"#,
        r#"<button type="button" class="wp-block-button__link">Soon</button>"#,
    ] {
        let body = format!(
            "<!-- wp:buttons -->\n<div class=\"wp-block-buttons\"><!-- wp:button -->\n\
             <div class=\"wp-block-button\">{link}</div>\n<!-- /wp:button --></div>\n<!-- /wp:buttons -->"
        );
        let out = fx.convert_str(&body, 1);
        assert!(
            codes(&out).contains(&"button_unlinked"),
            "{link}: {:?}",
            codes(&out)
        );
        assert_eq!(kinds(&out.tree.blocks), ["p"], "{link}");
        let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
            unreachable!()
        };
        assert_eq!(text(runs), "Soon");
    }
}

#[test]
fn an_empty_group_leaves_nothing() {
    let fx = Fixture::new();
    let body = "<!-- wp:buttons -->\n<div class=\"wp-block-buttons\"></div>\n<!-- /wp:buttons -->";
    let out = fx.convert_str(body, 1);
    assert!(out.tree.blocks.is_empty());
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

/// Two buttons in a `core/buttons` group, justified right.
const PAIR: &str = r#"<!-- wp:buttons {"layout":{"type":"flex","justifyContent":"right"}} -->
<div class="wp-block-buttons"><!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link" href="/a/">A</a></div>
<!-- /wp:button -->

<!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link" href="/b/">B</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;

#[test]
fn a_row_of_buttons_too_deep_for_a_layout_stacks_and_still_saves() {
    let fx = Fixture::new();
    let mut deep = PAIR.to_owned();
    for _ in 0..LAYOUT_DEPTH_MAX {
        deep = format!(
            r#"<!-- wp:columns --><div class="wp-block-columns"><!-- wp:column --><div class="wp-block-column">{deep}</div><!-- /wp:column --></div><!-- /wp:columns -->"#
        );
    }
    let out = fx.convert_str(&deep, 1);
    out.tree.validate().expect("a save keeps it");
    let mut cell = &out.tree.blocks;
    for _ in 0..LAYOUT_DEPTH_MAX {
        assert_eq!(kinds(cell), ["layout"]);
        cell = &cell[0].children[0].children;
    }
    // The innermost cell holds the buttons one above another, each aligned as the
    // group justified them.
    assert_eq!(kinds(cell), ["button", "button"]);
    assert_eq!(button(&cell[1]), ("B", "/b/", Some("right"), false));
    let codes: Vec<_> = out.issues.iter().map(|i| i.code).collect();
    assert_eq!(codes, ["layout_flattened"], "{:#?}", out.issues);
    assert!(out.issues[0].message.contains("nest at most 4 deep"));
}

#[test]
fn more_buttons_than_a_layout_holds_stack_with_a_note() {
    let fx = Fixture::new();
    let one = r#"<!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link" href="/a/">A</a></div>
<!-- /wp:button -->"#;
    let body = format!(
        "<!-- wp:buttons -->\n<div class=\"wp-block-buttons\">{}</div>\n<!-- /wp:buttons -->",
        one.repeat(13)
    );
    let out = fx.convert_str(&body, 1);
    assert_eq!(kinds(&out.tree.blocks), ["button"; 13]);
    let codes: Vec<_> = out.issues.iter().map(|i| i.code).collect();
    assert_eq!(codes, ["layout_flattened"], "{:#?}", out.issues);
    assert!(out.issues[0].message.contains("13 buttons"));
}
