//! Block styles: a block's `is-style-<name>` and a decorated container's look map to a
//! style the active theme declares, or are reported (`style_dropped`).

use super::*;
use crate::content::{CARD, Styles};

/// A theme declaring `card` for layouts and cells, `rounded` for images, `framed` for
/// galleries and `outline` for buttons: the example theme's kind of set.
struct Theme;
impl Styles for Theme {
    fn declares(&self, name: &str, kind: &str) -> bool {
        matches!(
            (name, kind),
            (CARD, "layout" | "cell")
                | ("rounded", "image")
                | ("framed", "gallery")
                | ("outline", "button")
        )
    }
}

const COLUMNS: &str = r##"<!-- wp:columns {"backgroundColor":"pale","className":"is-style-band"} -->
<div class="wp-block-columns is-style-band has-pale-background-color has-background"><!-- wp:column {"style":{"border":{"radius":"8px"},"shadow":"var:preset|shadow|natural"}} -->
<div class="wp-block-column"><!-- wp:paragraph -->
<p>One</p>
<!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"><!-- wp:paragraph -->
<p>Two</p>
<!-- /wp:paragraph --></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->"##;

#[test]
fn a_decorated_column_and_layout_become_cards_when_the_theme_has_them() {
    let fx = Fixture::new();
    let out = fx.convert_styled(COLUMNS, 1, &Theme);
    let layout = &out.tree.blocks[0];
    // `band` isn't declared, so the decorated layout falls back to `card`, and the
    // `band` it named is reported lost.
    assert_eq!(layout.style.as_deref(), Some(CARD));
    assert_eq!(layout.children[0].style.as_deref(), Some(CARD));
    assert_eq!(layout.children[1].style, None);
    assert_eq!(codes(&out), ["style_dropped"]);
    assert!(
        out.issues[0].message.starts_with(
            "a columns block's look (its block style \"band\") was not kept: the active \
             theme declares no matching block style for a layout"
        ),
        "{}",
        out.issues[0].message
    );
}

#[test]
fn a_flattened_columns_block_reports_its_columns_looks() {
    let fx = Fixture::new();
    // A paragraph among the columns: the columns block can't be a layout.
    let body = COLUMNS.replacen(
        "<!-- wp:column -->",
        "<!-- wp:paragraph -->\n<p>Stray</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:column -->",
        1,
    );
    let out = fx.convert_styled(&body, 1, &Theme);
    assert!(out.tree.blocks.iter().all(|b| b.style.is_none()));
    assert_eq!(kinds(&out.tree.blocks), ["p", "p", "p"]);
    assert_eq!(
        codes(&out),
        ["layout_flattened", "style_dropped", "style_dropped"]
    );
    assert!(
        out.issues[1].message.contains("did not become a layout"),
        "{}",
        out.issues[1].message
    );
    assert!(
        out.issues[2].message.starts_with(
            "a column block's look (its radius, shadow) was not kept: it did not become a cell"
        ),
        "{}",
        out.issues[2].message
    );
}

#[test]
fn an_image_in_a_gallery_wears_its_block_style() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:gallery {"linkTo":"none"} -->
<figure class="wp-block-gallery has-nested-images columns-default is-cropped"><!-- wp:image {"id":20,"className":"is-style-rounded"} -->
<figure class="wp-block-image is-style-rounded"><img src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg" alt="A" class="wp-image-20"/></figure>
<!-- /wp:image --></figure>
<!-- /wp:gallery -->"#;
    let out = fx.convert_styled(body, 1, &Theme);
    let gallery = &out.tree.blocks[0];
    assert_eq!(kinds(&out.tree.blocks), ["gallery"], "{:#?}", out.issues);
    assert_eq!(gallery.children[0].style.as_deref(), Some("rounded"));
    assert!(!codes(&out).contains(&"style_dropped"), "{:#?}", out.issues);

    let out = fx.convert_str(body, 1);
    assert_eq!(out.tree.blocks[0].children[0].style, None);
    assert_eq!(codes(&out), ["style_dropped"], "{:#?}", out.issues);
}

/// A framed gallery with a caption, which becomes a paragraph after the gallery.
const CAPTIONED_GALLERY: &str = r#"<!-- wp:gallery {"linkTo":"none","className":"is-style-framed"} -->
<figure class="wp-block-gallery has-nested-images columns-default is-cropped is-style-framed"><!-- wp:image {"id":20} -->
<figure class="wp-block-image"><img src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg" alt="A" class="wp-image-20"/></figure>
<!-- /wp:image --><figcaption class="blocks-gallery-caption wp-element-caption">Our cats</figcaption></figure>
<!-- /wp:gallery -->"#;

/// The `style_dropped` messages of `out`.
fn dropped(out: &Converted) -> Vec<&str> {
    out.issues
        .iter()
        .filter(|i| i.code == "style_dropped")
        .map(|i| i.message.as_str())
        .collect()
}

#[test]
fn a_captioned_gallery_wears_its_block_style() {
    let fx = Fixture::new();
    let out = fx.convert_styled(CAPTIONED_GALLERY, 1, &Theme);
    assert_eq!(
        kinds(&out.tree.blocks),
        ["gallery", "p"],
        "{:#?}",
        out.issues
    );
    assert_eq!(out.tree.blocks[0].style.as_deref(), Some("framed"));
    assert_eq!(out.tree.blocks[1].style, None);
    assert!(dropped(&out).is_empty(), "{:#?}", out.issues);
}

#[test]
fn a_captioned_gallery_under_no_styles_is_reported_once() {
    let fx = Fixture::new();
    let out = fx.convert_str(CAPTIONED_GALLERY, 1);
    assert_eq!(
        kinds(&out.tree.blocks),
        ["gallery", "p"],
        "{:#?}",
        out.issues
    );
    assert!(out.tree.blocks.iter().all(|b| b.style.is_none()));
    let dropped = dropped(&out);
    assert_eq!(dropped.len(), 1, "{dropped:#?}");
    assert!(
        dropped[0].starts_with(
            "a gallery block's look (its block style \"framed\") was not kept: the active \
             theme declares no matching block style for a gallery"
        ),
        "{}",
        dropped[0]
    );
}

#[test]
fn a_spilled_caption_leaves_the_image_and_its_gallery_styled() {
    let fx = Fixture::new();
    // The caption holds a list, which can't be caption text: it follows the picture.
    let image = r#"<!-- wp:image {"id":20,"className":"is-style-rounded"} -->
<figure class="wp-block-image is-style-rounded"><img src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg" alt="A" class="wp-image-20"/><figcaption class="wp-element-caption">Cats<ul><li>Tom</li></ul></figcaption></figure>
<!-- /wp:image -->"#;
    let out = fx.convert_styled(image, 1, &Theme);
    assert_eq!(
        kinds(&out.tree.blocks),
        ["img", "p", "list"],
        "{:#?}",
        out.issues
    );
    assert_eq!(out.tree.blocks[0].style.as_deref(), Some("rounded"));
    assert!(dropped(&out).is_empty(), "{:#?}", out.issues);

    let gallery = format!(
        r#"<!-- wp:gallery {{"linkTo":"none","className":"is-style-framed"}} -->
<figure class="wp-block-gallery has-nested-images columns-default is-style-framed">{image}</figure>
<!-- /wp:gallery -->"#
    );
    let out = fx.convert_styled(&gallery, 1, &Theme);
    assert_eq!(
        kinds(&out.tree.blocks),
        ["gallery", "p", "list"],
        "{:#?}",
        out.issues
    );
    assert_eq!(out.tree.blocks[0].style.as_deref(), Some("framed"));
    assert_eq!(
        out.tree.blocks[0].children[0].style.as_deref(),
        Some("rounded")
    );
    assert!(dropped(&out).is_empty(), "{:#?}", out.issues);
}

#[test]
fn a_decorated_group_reports_the_block_style_its_card_replaces() {
    let fx = Fixture::new();
    let body = r##"<!-- wp:group {"className":"is-style-x","style":{"border":{"width":"1px","color":"#ccc"}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group is-style-x has-border-color"><!-- wp:paragraph -->
<p>Details</p>
<!-- /wp:paragraph --></div>
<!-- /wp:group -->"##;
    let out = fx.convert_styled(body, 1, &Theme);
    assert_eq!(kinds(&out.tree.blocks), ["layout"], "{:#?}", out.issues);
    assert_eq!(out.tree.blocks[0].style.as_deref(), Some(CARD));
    assert_eq!(codes(&out), ["style_dropped"], "{:#?}", out.issues);
    assert!(
        out.issues[0].message.starts_with(
            "a group block's look (its block style \"x\") was not kept: the active theme \
             declares no matching block style for a layout"
        ),
        "{}",
        out.issues[0].message
    );
}

#[test]
fn without_a_matching_style_each_look_is_reported() {
    let fx = Fixture::new();
    let out = fx.convert_str(COLUMNS, 1);
    assert!(out.tree.blocks[0].style.is_none());
    let dropped: Vec<&str> = out
        .issues
        .iter()
        .filter(|i| i.code == "style_dropped")
        .map(|i| i.message.as_str())
        .collect();
    assert_eq!(dropped.len(), 2, "{dropped:#?}");
    assert!(
        dropped[0].starts_with(
            "a column block's look (its radius, shadow) was not kept: the active theme \
             declares no matching block style for a cell"
        ),
        "{}",
        dropped[0]
    );
    assert!(
        dropped[1].starts_with(
            "a columns block's look (its block style \"band\"; its background) was not kept"
        ),
        "{}",
        dropped[1]
    );
}

#[test]
fn a_decorated_group_becomes_a_one_cell_card() {
    let fx = Fixture::new();
    let body = r##"<!-- wp:group {"style":{"border":{"width":"1px","color":"#ccc"}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group has-border-color"><!-- wp:heading -->
<h2 class="wp-block-heading">Plan</h2>
<!-- /wp:heading -->

<!-- wp:paragraph -->
<p>Details</p>
<!-- /wp:paragraph --></div>
<!-- /wp:group -->"##;
    let out = fx.convert_styled(body, 1, &Theme);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    let layout = &out.tree.blocks[0];
    assert_eq!(kinds(&out.tree.blocks), ["layout"]);
    assert_eq!(layout.style.as_deref(), Some(CARD));
    assert_eq!(layout.children.len(), 1);
    assert_eq!(kinds(&layout.children[0].children), ["h", "p"]);

    // Without the style it flattens, as before, and says what look went with it.
    let out = fx.convert_str(body, 1);
    assert_eq!(kinds(&out.tree.blocks), ["h", "p"]);
    assert_eq!(codes(&out), ["layout_flattened", "style_dropped"]);
}

#[test]
fn an_image_and_a_button_wear_their_named_block_style() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:image {"id":20,"className":"is-style-rounded"} -->
<figure class="wp-block-image is-style-rounded"><img src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg" alt="A" class="wp-image-20"/></figure>
<!-- /wp:image -->

<!-- wp:buttons -->
<div class="wp-block-buttons"><!-- wp:button {"className":"is-style-outline"} -->
<div class="wp-block-button is-style-outline"><a class="wp-block-button__link wp-element-button" href="https://www.example.org/about/">About</a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->"#;
    let out = fx.convert_styled(body, 1, &Theme);
    let styles: Vec<Option<&str>> = out.tree.blocks.iter().map(|b| b.style.as_deref()).collect();
    assert_eq!(
        styles,
        [Some("rounded"), Some("outline")],
        "{:#?}",
        out.tree.blocks
    );
    assert!(!codes(&out).contains(&"style_dropped"), "{:#?}", out.issues);

    let out = fx.convert_str(body, 1);
    assert!(out.tree.blocks.iter().all(|b| b.style.is_none()));
    let dropped: Vec<&str> = out
        .issues
        .iter()
        .filter(|i| i.code == "style_dropped")
        .map(|i| i.message.as_str())
        .collect();
    assert_eq!(dropped.len(), 2, "{dropped:#?}");
    assert!(
        dropped[0].contains("its block style \"rounded\""),
        "{}",
        dropped[0]
    );
}

#[test]
fn a_converter_before_7_lost_what_is_now_a_style() {
    use crate::content::version::{STYLE_LOST, Summary, earlier_codes};
    let fx = Fixture::new();
    let now = Summary::of(&fx.convert_styled(COLUMNS, 1, &Theme));
    assert!(now.holds_style);
    for version in 0..7 {
        assert!(
            earlier_codes(version, &now, None).contains(STYLE_LOST),
            "{version}"
        );
    }
    assert_eq!(earlier_codes(7, &now, None), now.codes);
    // Under a theme with no styles nothing is kept, so nothing is converted again for it.
    let plain = Summary::of(&fx.convert_str(COLUMNS, 1));
    assert!(!plain.holds_style);
    assert!(!earlier_codes(6, &plain, None).contains(STYLE_LOST));
}
