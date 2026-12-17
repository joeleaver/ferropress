//! Font sizes, from every place WordPress writes one: kept on a paragraph or heading when
//! the theme declares a size of that name, reported otherwise, never silently lost.

use super::media_text::{folio, folio_under};
use super::*;
use crate::content::version::{FONT_SIZE_LOST, Summary, earlier_codes};
use crate::content::{Styles, matching_size};

/// A theme with these sizes.
struct Sizes(&'static [&'static str]);

impl Styles for Sizes {
    fn declares(&self, _: &str, _: &str) -> bool {
        false
    }
    fn font_size(&self, slug: &str) -> Option<String> {
        matching_size(self.0.iter().copied(), slug).map(str::to_owned)
    }
}

const THEME: Sizes = Sizes(&["small", "medium", "large", "x-large", "2xl"]);

fn convert_sized(body: &str) -> Converted {
    Fixture::new().convert_styled(body, 1, &THEME)
}

/// Every paragraph's and heading's text and size, in order, at any depth.
fn sized(blocks: &[Block]) -> Vec<(String, Option<&str>)> {
    blocks
        .iter()
        .flat_map(|b| {
            let own = match &b.kind {
                BlockKind::Paragraph {
                    runs, font_size, ..
                }
                | BlockKind::Heading {
                    runs, font_size, ..
                } => Some((text(runs), font_size.as_deref())),
                _ => None,
            };
            own.into_iter().chain(sized(&b.children))
        })
        .collect()
}

fn dropped(c: &Converted) -> Vec<&str> {
    c.issues
        .iter()
        .filter(|i| i.code == "font_size_dropped")
        .map(|i| i.message.as_str())
        .collect()
}

fn pairs<'a>(want: &[(&str, Option<&'a str>)]) -> Vec<(String, Option<&'a str>)> {
    want.iter().map(|(t, s)| ((*t).to_owned(), *s)).collect()
}

#[test]
fn the_block_editors_sizes_become_the_themes_of_the_same_name() {
    let out = folio_under(None, 303, &THEME);
    let got = sized(&out.tree.blocks);
    let sizes: Vec<Option<&str>> = got.iter().map(|(_, s)| *s).collect();
    assert_eq!(
        sizes,
        [
            Some("x-large"),
            Some("large"),
            None,
            Some("small"),
            Some("small"),
            None,
            None
        ],
        "{got:#?}"
    );
    let lost = dropped(&out);
    assert_eq!(lost.len(), 2, "{lost:?}");
    assert!(lost[0].contains("\"huge\"") && lost[0].contains("declares no size"));
    assert!(lost[1].contains("22px") && lost[1].contains("custom size"));
    // A heading keeps its alignment beside its size.
    assert!(matches!(
        &out.tree.blocks[0].kind,
        BlockKind::Heading { align: Some(a), .. } if a == "center"
    ));
}

#[test]
fn the_front_pages_medium_paragraphs_are_medium_inside_their_cells() {
    let out = folio_under(None, 301, &THEME);
    let got = sized(&out.tree.blocks);
    let medium = got.iter().filter(|(_, s)| *s == Some("medium")).count();
    assert_eq!((got.len(), medium), (4, 3), "{got:#?}");
    assert!(dropped(&out).is_empty());
    // Under a theme that declares no sizes each is reported: the same one, once.
    let out = folio(None, 301);
    assert!(sized(&out.tree.blocks).iter().all(|(_, s)| s.is_none()));
    assert_eq!(dropped(&out).len(), 1, "{:?}", dropped(&out));
}

#[test]
fn the_attribute_or_the_class_alone_is_enough() {
    let out = convert_sized(
        "<!-- wp:paragraph {\"fontSize\":\"2xl\"} --><p class=\"has-2-xl-font-size\">Both</p><!-- /wp:paragraph -->\
         <!-- wp:paragraph {\"fontSize\":\"large\"} --><p>Attribute</p><!-- /wp:paragraph -->\
         <!-- wp:paragraph --><p class=\"has-2-xl-font-size\">Class</p><!-- /wp:paragraph -->\
         <!-- wp:paragraph {\"style\":{\"typography\":{\"fontSize\":\"var:preset|font-size|small\"}}} --><p>Reference</p><!-- /wp:paragraph -->",
    );
    assert_eq!(
        sized(&out.tree.blocks),
        pairs(&[
            ("Both", Some("2xl")),
            ("Attribute", Some("large")),
            ("Class", Some("2xl")),
            ("Reference", Some("small")),
        ])
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn classic_markup_hands_a_size_down_to_paragraphs_but_not_headings() {
    let out = convert_sized(
        "<p class=\"has-large-font-size\">Own</p>\n\n\
         <div class=\"has-small-font-size\"><h2>Heading</h2><p>Inherited</p>\
         <p class=\"has-large-font-size\">Own again</p><p style=\"font-size: 9px\">Custom</p></div>\n\n\
         <ul class=\"has-small-font-size\"><li>One<ol class=\"has-large-font-size\"><li>Nested</li></ol></li>\
         <li class=\"has-medium-font-size\">Two</li></ul>\n\nAfter",
    );
    assert_eq!(
        sized(&out.tree.blocks),
        pairs(&[
            ("Own", Some("large")),
            ("Heading", None),
            ("Inherited", Some("small")),
            ("Own again", Some("large")),
            ("Custom", None),
            ("One", Some("small")),
            ("Nested", Some("large")),
            ("Two", Some("medium")),
            ("After", None),
        ])
    );
    assert_eq!(dropped(&out).len(), 1, "{:?}", dropped(&out));
}

#[test]
fn a_size_on_anything_else_is_reported() {
    for body in [
        "<!-- wp:quote {\"fontSize\":\"large\"} --><blockquote class=\"wp-block-quote has-large-font-size\"><p>Said</p></blockquote><!-- /wp:quote -->",
        "<!-- wp:quote --><blockquote class=\"wp-block-quote\"><!-- wp:paragraph {\"fontSize\":\"large\"} --><p class=\"has-large-font-size\">Said</p><!-- /wp:paragraph --></blockquote><!-- /wp:quote -->",
        "<!-- wp:group {\"fontSize\":\"large\"} --><div class=\"wp-block-group has-large-font-size\"><!-- wp:paragraph --><p>In a group</p><!-- /wp:paragraph --></div><!-- /wp:group -->",
        "<!-- wp:columns --><div class=\"wp-block-columns\"><!-- wp:column {\"fontSize\":\"large\"} --><div class=\"wp-block-column has-large-font-size\"><!-- wp:paragraph --><p>In a column</p><!-- /wp:paragraph --></div><!-- /wp:column --></div><!-- /wp:columns -->",
        "<!-- wp:buttons --><div class=\"wp-block-buttons\"><!-- wp:button {\"fontSize\":\"large\"} --><div class=\"wp-block-button has-custom-font-size has-large-font-size\"><a class=\"wp-block-button__link\" href=\"/go\">Go</a></div><!-- /wp:button --></div><!-- /wp:buttons -->",
        "<div class=\"wp-block-button\"><a class=\"wp-block-button__link has-large-font-size has-custom-font-size\" href=\"/go\">Go</a></div>",
        "<!-- wp:code {\"fontSize\":\"large\"} --><pre class=\"wp-block-code has-large-font-size\"><code>let x;</code></pre><!-- /wp:code -->",
        "<p>Some <span class=\"has-large-font-size\">larger</span> words</p>",
        "<p>Some <span style=\"color:red;font-size:30px\">larger</span> words</p>",
        "<blockquote><p>Said</p><cite style=\"font-size:14px\">Someone</cite></blockquote>",
        "<div class=\"has-large-font-size\"><blockquote>Said</blockquote></div>",
        "<ul><li class=\"has-large-font-size\"><h3>A heading</h3></li></ul>",
        "<ul><li>One <em class=\"has-large-font-size\">larger</em></li></ul>",
        "<table><tr><td class=\"has-large-font-size\">A cell</td><td>B</td></tr></table>",
        "<figure><img src=\"https://old.example/a.png\"><figcaption class=\"has-small-font-size\">A caption</figcaption></figure>",
        "<!-- wp:image --><figure class=\"wp-block-image\"><img src=\"https://old.example/a.png\"/><figcaption>A <span style=\"font-size:9px\">caption</span></figcaption></figure><!-- /wp:image -->",
        "[caption width=\"9\"]<img src=\"https://old.example/a.png\"> A <span style=\"font-size:9px\">caption</span>[/caption]",
        "<div class=\"wp-block-buttons has-large-font-size\"><div class=\"wp-block-button\"><a class=\"wp-block-button__link\" href=\"/go\">Go</a></div></div>",
        "<div class=\"wp-block-button\"><a class=\"wp-block-button__link\" href=\"/go\"><span style=\"font-size:20px\">Go</span></a></div>",
        "<!-- wp:button --><div class=\"wp-block-button\"><a class=\"wp-block-button__link\" href=\"/go\"><span style=\"font-size:20px\">Go</span></a></div><!-- /wp:button -->",
    ] {
        let out = convert_sized(body);
        assert_eq!(dropped(&out).len(), 1, "{body}: {:?}", out.issues);
        assert!(
            sized(&out.tree.blocks).iter().all(|(_, s)| s.is_none()),
            "{body}"
        );
        assert!(out.issues.iter().any(|i| i.detail.is_some()), "{body}");
    }
}

#[test]
fn a_size_on_a_few_words_never_splits_the_text_around_them() {
    for size in ["style=\"font-size:14px\"", "class=\"has-large-font-size\""] {
        for tag in ["span", "strong", "a"] {
            let words = format!("Intro <{tag} {size}>word</{tag}> outro");
            for body in [words.clone(), format!("<div>{words}</div>")] {
                let out = convert_sized(&body);
                assert_eq!(
                    sized(&out.tree.blocks),
                    pairs(&[("Intro word outro", None)]),
                    "{body}"
                );
                assert_eq!(dropped(&out).len(), 1, "{body}: {:?}", out.issues);
            }
        }
    }
}

#[test]
fn text_that_becomes_paragraphs_keeps_the_size_it_had() {
    let out = convert_sized(
        "<dl><dt class=\"has-large-font-size\">Term</dt><dd class=\"has-small-font-size\">Meaning</dd></dl>\
         <details><summary class=\"has-medium-font-size\">More</summary><p>Hidden</p></details>\
         <table class=\"has-small-font-size\"><caption class=\"has-large-font-size\">Title</caption><tr><td>A</td><td>B</td></tr></table>",
    );
    assert_eq!(
        sized(&out.tree.blocks),
        pairs(&[
            ("Term", Some("large")),
            ("Meaning", Some("small")),
            ("More", Some("medium")),
            ("Hidden", None),
            ("Title", Some("large")),
            ("A | B", Some("small")),
        ])
    );
    assert!(dropped(&out).is_empty(), "{:?}", dropped(&out));
}

#[test]
fn a_size_around_text_with_its_own_or_repeated_inside_it_is_no_loss() {
    let out = convert_sized(
        "<div class=\"has-large-font-size\"><p class=\"has-small-font-size\">Own</p></div>\
         <p class=\"has-large-font-size\">Same <span class=\"has-large-font-size\">again</span></p>",
    );
    assert_eq!(
        sized(&out.tree.blocks),
        pairs(&[("Own", Some("small")), ("Same again", Some("large"))])
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn a_size_on_text_of_which_a_quote_took_some_is_reported() {
    let out = convert_sized(
        "<div class=\"has-large-font-size\"><p>Kept</p><blockquote>Said</blockquote></div>",
    );
    assert_eq!(sized(&out.tree.blocks), pairs(&[("Kept", Some("large"))]));
    assert_eq!(dropped(&out).len(), 1, "{:?}", out.issues);
}

#[test]
fn a_size_on_nothing_shown_is_no_loss() {
    let out = convert_sized(
        "<!-- wp:paragraph {\"fontSize\":\"huge\"} --><p class=\"has-huge-font-size\"></p><!-- /wp:paragraph -->\
         <!-- wp:paragraph {\"style\":{\"typography\":{\"fontSize\":\"22px\"}}} --><p style=\"font-size:22px\"></p><!-- /wp:paragraph -->\
         <!-- wp:buttons {\"fontSize\":\"huge\"} --><div class=\"wp-block-buttons has-huge-font-size\"></div><!-- /wp:buttons -->\
         <!-- wp:paragraph --><p class=\"has-huge-font-size\"></p><!-- /wp:paragraph -->\
         <!-- wp:paragraph --><p style=\"font-size:inherit\">Text</p><!-- /wp:paragraph -->",
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn each_lost_size_is_reported_once_for_a_body() {
    let body = "<p><span style=\"font-size:14px\">Pasted</span></p>".repeat(50)
        + "<p><span style=\"font-size:15px\">Pasted</span></p>";
    assert_eq!(dropped(&convert_sized(&body)).len(), 2);
}

#[test]
fn a_converter_before_11_dropped_every_size_without_a_word() {
    let kept = Summary::of(&folio_under(None, 301, &THEME));
    assert!(kept.holds_font_size);
    assert!(!kept.codes.contains("font_size_dropped"));
    for version in 0..11 {
        assert!(
            earlier_codes(version, &kept, None).contains(FONT_SIZE_LOST),
            "{version}"
        );
    }
    assert_eq!(earlier_codes(11, &kept, None), kept.codes);
    // Nothing kept, nothing to convert again for.
    let lost = Summary::of(&folio(None, 301));
    assert!(!lost.holds_font_size);
    assert!(!earlier_codes(10, &lost, None).contains(FONT_SIZE_LOST));
}
