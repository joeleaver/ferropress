//! A paragraph's or heading's alignment, from every place WordPress writes it: the
//! block editor's class and attributes, inline `text-align`, `align="…"` and
//! `<center>` in classic content, inherited from a block that holds the text.

use super::*;

/// Each block's kind and alignment, in order (`p`, `h`, …).
fn aligned(blocks: &[Block]) -> Vec<(&'static str, Option<&str>)> {
    blocks
        .iter()
        .zip(kinds(blocks))
        .map(|(b, k)| {
            let align = match &b.kind {
                BlockKind::Paragraph { align, .. } | BlockKind::Heading { align, .. } => {
                    align.as_deref()
                }
                _ => None,
            };
            (k, align)
        })
        .collect()
}

#[test]
fn the_block_editors_classes_and_attributes_become_alignment() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:heading {"textAlign":"center","level":3} -->
<h3 class="wp-block-heading has-text-align-center">Rooms</h3>
<!-- /wp:heading -->

<!-- wp:paragraph {"align":"right"} -->
<p class="has-text-align-right">Older paragraph</p>
<!-- /wp:paragraph -->

<!-- wp:paragraph {"style":{"typography":{"textAlign":"justify"}}} -->
<p>Newer paragraph, its markup saying nothing</p>
<!-- /wp:paragraph -->

<!-- wp:heading {"align":"wide"} -->
<h2 class="wp-block-heading alignwide">A wide heading is not aligned</h2>
<!-- /wp:heading -->

<!-- wp:paragraph -->
<p>Plain</p>
<!-- /wp:paragraph -->"#;
    let out = fx.convert_str(body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    assert_eq!(
        aligned(&out.tree.blocks),
        [
            ("h", Some("center")),
            ("p", Some("right")),
            ("p", Some("justify")),
            ("h", None),
            ("p", None),
        ]
    );
}

#[test]
fn classic_contents_inline_style_attribute_and_center_become_alignment() {
    let fx = Fixture::new();
    let body = "<p style=\"color: red; text-align: justify !important\">Styled</p>\n\n\
        <p align=\"center\">Old attribute</p>\n\n\
        <h2 style=\"text-align:start\">Start is the theme's default</h2>\n\n\
        <center>Centred\n\nTwice</center>\n\n\
        <div style=\"text-align: right\"><h4>Inherited</h4>\n<p>Inherited too</p></div>\n\n\
        After";
    let out = fx.convert_str(body, 1);
    assert_eq!(
        aligned(&out.tree.blocks),
        [
            ("p", Some("justify")),
            ("p", Some("center")),
            ("h", None),
            ("p", Some("center")),
            ("p", Some("center")),
            ("h", Some("right")),
            ("p", Some("right")),
            ("p", None),
        ]
    );
}

#[test]
fn a_paragraphs_own_alignment_wins_over_the_one_it_sits_in() {
    let fx = Fixture::new();
    let body = "<div style=\"text-align:center\"><p>Centred</p>\
        <p style=\"text-align:left\">Left</p><p class=\"has-text-align-right\">Right</p></div>";
    let out = fx.convert_str(body, 1);
    assert_eq!(
        aligned(&out.tree.blocks),
        [
            ("p", Some("center")),
            ("p", Some("left")),
            ("p", Some("right"))
        ]
    );
}

#[test]
fn a_list_items_text_inherits_its_lists_alignment() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        "<ul style=\"text-align:center\"><li>One</li><li style=\"text-align:right\">Two\
         <ul><li>Nested</li></ul></li></ul>",
        1,
    );
    assert_eq!(kinds(&out.tree.blocks), ["list"]);
    assert_eq!(
        aligned(&out.tree.blocks[0].children),
        [("p", Some("center")), ("p", Some("right")), ("list", None)]
    );
    // A list inside an item inherits that item's alignment.
    assert_eq!(
        aligned(&out.tree.blocks[0].children[2].children),
        [("p", Some("right"))]
    );
}

#[test]
fn an_inline_elements_alignment_does_nothing() {
    let fx = Fixture::new();
    let out = fx.convert_str("<p>a <span style=\"text-align:center\">b</span> c</p>", 1);
    assert_eq!(aligned(&out.tree.blocks), [("p", None)]);
}
