//! The colour words are drawn in, kept on their runs (`content::text_color`).

use super::*;
use crate::content::version::{Summary, TEXT_COLOR_LOST, earlier_codes};

/// A theme that declares these colours.
pub(super) struct Palette(&'static [&'static str]);

impl Styles for Palette {
    fn declares(&self, _: &str, _: &str) -> bool {
        false
    }
    fn color(&self, slug: &str) -> Option<String> {
        matching_color(self.0.iter().copied(), slug).map(str::to_owned)
    }
}

pub(super) const THEME: Palette = Palette(&["accent", "vividred", "white"]);

pub(super) fn convert(body: &str) -> Converted {
    Fixture::new().convert_styled(body, 1, &THEME)
}

/// Each run's text and colour, of every block with runs, in order.
pub(super) fn colored(blocks: &[Block]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph { runs, .. }
            | BlockKind::Heading { runs, .. }
            | BlockKind::Quote { runs }
            | BlockKind::Image { caption: runs, .. } => out.extend(
                runs.iter()
                    .filter(|r| !r.text.trim().is_empty())
                    .map(|r| (r.text.trim().to_owned(), r.color.clone())),
            ),
            _ => {}
        }
        out.extend(colored(&b.children));
    }
    out
}

pub(super) fn pair(text: &str, color: Option<&str>) -> (String, Option<String>) {
    (text.to_owned(), color.map(str::to_owned))
}

/// The body's note about colours and fonts its text loses, if any.
pub(super) fn lost_note(c: &Converted) -> Option<&str> {
    c.issues
        .iter()
        .find(|i| i.code == "style_dropped" && i.message.starts_with("colours and fonts"))
        .map(|i| i.message.as_str())
}

#[test]
fn every_inline_form_keeps_its_colour() {
    let out = convert(
        "<!-- wp:paragraph --><p>\
         <mark style=\"background-color:rgba(0, 0, 0, 0)\" class=\"has-inline-color \
         has-vivid-red-color\">theme</mark> \
         <mark style=\"background-color:transparent\" class=\"has-inline-color \
         has-pale-pink-color\">palette</mark> \
         <span style=\"color: #33CCCC;\">hex</span> \
         <span style=\"color:var(--wp--preset--color--accent)\">variable</span> \
         <font color=\"#00f\">font</font> \
         <span style=\"color:red\">keyword</span> \
         <span style=\"color:rgb(0 128 0 / 50%)\">rgb</span> \
         <a href=\"/x\" style=\"color:#123456\">link</a>\
         </p><!-- /wp:paragraph -->",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("theme", Some("vividred")),
            // Not the theme's, so WordPress's default palette's exact colour.
            pair("palette", Some("#f78da7")),
            pair("hex", Some("#33cccc")),
            pair("variable", Some("accent")),
            pair("font", Some("#0000ff")),
            // A CSS keyword is its exact colour, never a theme's of that name.
            pair("keyword", Some("#ff0000")),
            pair("rgb", Some("#00800080")),
            pair("link", Some("#123456")),
        ]
    );
    assert_eq!(lost_note(&out), None, "{:?}", out.issues);
}

#[test]
fn a_paragraph_or_headings_own_colour_is_on_all_its_words() {
    let out = convert(
        "<!-- wp:heading {\"textColor\":\"accent\"} --><h2 class=\"has-accent-color \
         has-text-color\">A <em>coloured</em> heading</h2><!-- /wp:heading -->\
         <!-- wp:paragraph {\"style\":{\"color\":{\"text\":\"#a1260d\"}}} -->\
         <p style=\"color:#a1260d\">All of it, <span style=\"color:#000\">but this</span></p>\
         <!-- /wp:paragraph -->",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("A", Some("accent")),
            pair("coloured", Some("accent")),
            pair("heading", Some("accent")),
            pair("All of it,", Some("#a1260d")),
            pair("but this", Some("#000000")),
        ]
    );
    assert_eq!(lost_note(&out), None, "{:?}", out.issues);
}

#[test]
fn a_colour_on_a_real_background_is_kept_by_neither() {
    let out = convert(
        "<p><span style=\"color:#fff;background-color:#000\">own</span> \
         <span style=\"background:#000\"><b style=\"color:#fff\">around</b></span> \
         <mark class=\"has-inline-color has-white-color\">marked</mark> \
         <span class=\"has-black-background-color\"><i style=\"color:#fff\">classed</i></span>\
         </p>\n\n\
         <!-- wp:paragraph {\"textColor\":\"white\",\"backgroundColor\":\"black\"} -->\
         <p class=\"has-white-color has-black-background-color has-text-color \
         has-background\">block</p><!-- /wp:paragraph -->",
    );
    assert!(
        colored(&out.tree.blocks).iter().all(|(_, c)| c.is_none()),
        "{:?}",
        colored(&out.tree.blocks)
    );
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 5 places"), "{note}");
    assert!(note.contains("background colour in 5 places"), "{note}");
}

#[test]
fn a_transparent_background_is_none() {
    let out = convert(
        "<p><span style=\"background-color:rgba(10,20,30,0);color:#fff\">a</span> \
         <span style=\"background:transparent;color:#fff\">b</span></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("a", Some("#ffffff")), pair("b", Some("#ffffff"))]
    );
}

#[test]
fn a_containers_colour_is_reported_not_kept() {
    for (open, close) in [
        (
            "<!-- wp:group {\"textColor\":\"white\"} --><div class=\"wp-block-group \
             has-white-color has-text-color\">",
            "</div><!-- /wp:group -->",
        ),
        (
            "<!-- wp:columns --><div class=\"wp-block-columns\"><!-- wp:column \
             {\"textColor\":\"white\"} --><div class=\"wp-block-column has-white-color \
             has-text-color\">",
            "</div><!-- /wp:column --></div><!-- /wp:columns -->",
        ),
    ] {
        let out = convert(&format!(
            "{open}<!-- wp:paragraph --><p>Inside</p><!-- /wp:paragraph -->{close}"
        ));
        assert_eq!(colored(&out.tree.blocks), [pair("Inside", None)], "{open}");
        let note = lost_note(&out).expect("reported");
        assert!(note.contains("text colour in 1 place (white)"), "{note}");
    }
}

#[test]
fn a_colour_it_cant_keep_is_reported() {
    let out = convert(
        "<p><span class=\"has-inline-color has-brand-ink-color\">old theme's</span> \
         <span style=\"color:var(--brand)\">variable</span> \
         <span style=\"color:#33cccc\">kept</span></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            // Words with no colour kept are one run.
            pair("old theme's variable", None),
            pair("kept", Some("#33cccc")),
        ]
    );
    let note = lost_note(&out).expect("reported");
    assert!(
        note.contains("text colour in 2 places (brand-ink, var(--brand))"),
        "{note}"
    );
}

#[test]
fn words_that_become_no_text_report_their_colour() {
    // A preformatted block's code, and a button's label, keep no colour.
    let out = convert(
        "<pre><span style=\"color:#f00\">code</span></pre>\n\n\
         <!-- wp:button --><div class=\"wp-block-button\"><a class=\"wp-block-button__link\" \
         href=\"/a\"><span style=\"color:#0f0\">Go</span></a></div><!-- /wp:button -->",
    );
    let note = lost_note(&out).expect("reported");
    assert!(
        note.contains("text colour in 2 places (#0f0, #f00)"),
        "{note}"
    );
}

#[test]
fn a_quote_and_a_caption_keep_their_colour() {
    let out = convert(
        "<blockquote><p>Said <span style=\"color:#00f\">blue</span></p></blockquote>\n\n\
         <!-- wp:image --><figure class=\"wp-block-image\"><img src=\"http://example.com/x.jpg\"/>\
         <figcaption>A <span style=\"color:#0a0\">green</span> caption</figcaption></figure>\
         <!-- /wp:image -->",
    );
    let got = colored(&out.tree.blocks);
    assert!(got.contains(&pair("blue", Some("#0000ff"))), "{got:?}");
    assert!(got.contains(&pair("green", Some("#00aa00"))), "{got:?}");
}

#[test]
fn a_theme_name_is_found_whatever_the_slugs_hyphens_and_case() {
    let out = convert(
        "<p><span class=\"has-inline-color has-Vivid-Red-color\">a</span> \
         <span class=\"has-inline-color has-vividred-color\">b</span></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("a", Some("vividred")), pair("b", Some("vividred"))]
    );
}

#[test]
fn hostile_values_are_not_kept() {
    let out = convert(
        "<p><span style=\"color:red;background:url(javascript:x)\">a</span> \
         <span style=\"color:expression(alert(1))\">b</span> \
         <span style=\"color:#000000&quot; onmouseover=&quot;x\">c</span> \
         <span class=\"has-inline-color has-a&quot;b-color\">d</span></p>",
    );
    for (text, color) in colored(&out.tree.blocks) {
        if let Some(c) = &color {
            assert!(ferropress_core::is_text_color(c), "{text}: {c}");
        }
        assert_ne!(text, "b", "expression() is no colour, so b is plain");
    }
    out.tree.validate().expect("a kept colour validates");
}

#[test]
fn a_body_that_keeps_a_colour_is_converted_again_after_an_upgrade() {
    let kept = Summary::of(&convert("<p><span style=\"color:#f00\">red</span></p>"));
    assert!(kept.holds_text_color);
    for version in [0, 12, 14] {
        assert!(
            earlier_codes(version, &kept, None).contains(TEXT_COLOR_LOST),
            "{version}"
        );
    }
    assert!(!earlier_codes(CONVERTER_VERSION, &kept, None).contains(TEXT_COLOR_LOST));
    let plain = Summary::of(&convert("<p>plain</p>"));
    assert!(!plain.holds_text_color);
    assert!(!earlier_codes(14, &plain, None).contains(TEXT_COLOR_LOST));
}
