//! The colour words are drawn in, kept on their runs (`content::text_color`).

use super::*;
use crate::content::version::{LINK_COLOR_FORCED, Summary, TEXT_COLOR_LOST, earlier_codes};

/// A theme that declares these colours.
struct Palette(&'static [&'static str]);

impl Styles for Palette {
    fn declares(&self, _: &str, _: &str) -> bool {
        false
    }
    fn color(&self, slug: &str) -> Option<String> {
        matching_color(self.0.iter().copied(), slug).map(str::to_owned)
    }
}

const THEME: Palette = Palette(&["accent", "vividred", "white"]);

fn convert(body: &str) -> Converted {
    Fixture::new().convert_styled(body, 1, &THEME)
}

/// Each run's text and colour, of every block with runs, in order.
fn colored(blocks: &[Block]) -> Vec<(String, Option<String>)> {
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

fn pair(text: &str, color: Option<&str>) -> (String, Option<String>) {
    (text.to_owned(), color.map(str::to_owned))
}

/// The body's note about colours and fonts its text loses, if any.
fn lost_note(c: &Converted) -> Option<&str> {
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

#[test]
fn a_link_keeps_no_colour_from_outside_it() {
    for (open, close) in [
        ("<p><span style=\"color:#555\">", "</span></p>"),
        ("<p><font color=\"#555555\">", "</font></p>"),
        (
            "<p><mark style=\"background-color:rgba(0, 0, 0, 0);color:#555\" \
             class=\"has-inline-color\">",
            "</mark></p>",
        ),
        ("<p style=\"color:#555\">", "</p>"),
        ("<h2 style=\"color:#555\">", "</h2>"),
        ("<blockquote><p style=\"color:#555\">", "</p></blockquote>"),
    ] {
        let out = convert(&format!(
            "{open}see <a href=\"/x\"><em>this</em></a> now{close}"
        ));
        assert_eq!(
            colored(&out.tree.blocks),
            [
                pair("see", Some("#555555")),
                pair("this", None),
                pair("now", Some("#555555")),
            ],
            "{open}"
        );
        assert_eq!(lost_note(&out), None, "{open}: {:?}", out.issues);
    }
    // Theme colour classes, on words and on a block.
    let out = convert(
        "<p><span class=\"has-inline-color has-accent-color\">a <a href=\"/x\">b</a></span></p>\
         <h2 class=\"has-accent-color has-text-color\">c <a href=\"/x\">d</a></h2>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("a", Some("accent")),
            pair("b", None),
            pair("c", Some("accent")),
            pair("d", None),
        ]
    );
}

#[test]
fn a_link_keeps_a_colour_set_on_it_or_inside_it() {
    let out = convert(
        "<p style=\"color:#555\"><a href=\"/a\" style=\"color:#f00\">on</a> \
         <a href=\"/b\">x <span style=\"color:#0f0\">inside</span> y</a> \
         <a href=\"/c\" class=\"has-accent-color\">class</a> \
         <a href=\"/d\" style=\"color:inherit\">asked</a> \
         <a href=\"/e\"><span style=\"color:inherit\">the link's</span></a></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("on", Some("#ff0000")),
            pair("x", None),
            pair("inside", Some("#00ff00")),
            pair("y", None),
            pair("class", Some("accent")),
            // The link itself asks for the colour around it.
            pair("asked", Some("#555555")),
            pair("the link's", None),
        ]
    );
}

#[test]
fn words_that_become_no_link_keep_the_colour_around_them() {
    let out = convert(
        "<p style=\"color:#555\"><a name=\"here\">anchor</a> and \
         <a href=\"javascript:x()\">unsafe</a></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("anchor and unsafe", Some("#555555"))]
    );
}

#[test]
fn a_colour_only_a_link_was_under_is_no_loss() {
    // Neither could be kept, but the link was drawn in neither.
    let out = convert("<p><span style=\"color:var(--brand)\"><a href=\"/x\">go</a></span></p>");
    assert_eq!(lost_note(&out), None, "{:?}", out.issues);
    // The background around it is still reported, and still drops the link's own colour.
    let out = convert(
        "<p><span style=\"background-color:#000\"><a href=\"/x\" style=\"color:#fff\">go</a>\
         </span></p>",
    );
    assert_eq!(colored(&out.tree.blocks), [pair("go", None)]);
    let note = lost_note(&out).expect("reported");
    assert!(
        note.contains("text colour in 1 place (#fff)")
            && note.contains("background colour in 1 place (#000)"),
        "{note}"
    );
}

#[test]
fn a_body_whose_link_took_the_texts_colour_is_converted_again_after_an_upgrade() {
    let now = Summary::of(&convert(
        "<p style=\"color:#555\">see <a href=\"/x\">this</a></p>",
    ));
    assert!(now.codes.is_empty(), "{:?}", now.codes);
    for version in 15..19 {
        assert!(
            earlier_codes(version, &now, None).contains(LINK_COLOR_FORCED),
            "{version}"
        );
    }
    // Converters before 15 put no colour on anything, and this one does it right.
    assert!(!earlier_codes(14, &now, None).contains(LINK_COLOR_FORCED));
    assert!(!earlier_codes(CONVERTER_VERSION, &now, None).contains(LINK_COLOR_FORCED));
    for same in [
        "<p style=\"color:#555\">no link</p>",
        "<p>see <a href=\"/x\" style=\"color:#f00\">this</a></p>",
        "<p>see <a href=\"/x\">this</a></p>",
    ] {
        let now = Summary::of(&convert(same));
        assert!(
            !earlier_codes(18, &now, None).contains(LINK_COLOR_FORCED),
            "{same}"
        );
    }
}

/// A paragraph with these colour attributes, saved with `class`, holding `html`.
fn block_p(attrs: &str, class: &str, html: &str) -> String {
    format!(
        "<!-- wp:paragraph {{{attrs}}} --><p class=\"{class}\">{html}</p><!-- /wp:paragraph -->"
    )
}

const ACCENT_LINKS: &str = r#""elements":{"link":{"color":{"text":"var:preset|color|accent"}}}"#;

#[test]
fn a_blocks_own_link_colour_is_on_its_links() {
    // As the editor writes it when a text colour is picked while the two are the same.
    let out = convert(&block_p(
        &format!(r#""textColor":"accent","style":{{{ACCENT_LINKS}}}"#),
        "has-accent-color has-text-color has-link-color",
        "see <a href=\"/x\">this</a> and <a href=\"/y\" style=\"color:#0f0\">that</a>",
    ));
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("see", Some("accent")),
            pair("this", Some("accent")),
            pair("and", Some("accent")),
            pair("that", Some("#00ff00")),
        ]
    );
    assert_eq!(lost_note(&out), None, "{:?}", out.issues);
    // Converters 15 to 18 did the same with it, so there is nothing to convert again.
    assert!(!earlier_codes(18, &Summary::of(&out), None).contains(LINK_COLOR_FORCED));

    // A colour of the links' own, and nothing on the words around them.
    let out = convert(&block_p(
        r##""style":{"elements":{"link":{"color":{"text":"#f00"}}}}"##,
        "has-link-color",
        "see <a href=\"/x\">this</a>",
    ));
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("see", None), pair("this", Some("#ff0000"))]
    );
    // They dropped that one.
    assert!(earlier_codes(18, &Summary::of(&out), None).contains(LINK_COLOR_FORCED));
}

#[test]
fn a_link_colour_reaches_the_links_of_a_block_inside_another() {
    let inner = block_p(
        r##""style":{"elements":{"link":{"color":{"text":"#f00"}}}}"##,
        "has-link-color",
        "<a href=\"/x\">inner</a>",
    );
    let out = convert(&format!(
        "<!-- wp:quote {{\"style\":{{{ACCENT_LINKS}}}}} --><blockquote class=\"wp-block-quote\">{inner}\
         <!-- wp:paragraph --><p><a href=\"/y\">outer</a></p><!-- /wp:paragraph --></blockquote>\
         <!-- /wp:quote --><!-- wp:paragraph --><p><a href=\"/z\">after</a></p><!-- /wp:paragraph -->"
    ));
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("inner", Some("#ff0000")),
            pair("outer", Some("accent")),
            pair("after", None),
        ]
    );
}

#[test]
fn a_link_colour_that_cant_be_kept_is_reported() {
    // An unknown one, one that would break out of its attribute, and one on a background.
    for (value, class) in [
        ("var:preset|color|brand", "has-link-color"),
        (r#"red\" onclick=\"x"#, "has-link-color"),
        ("#fff", "has-black-background-color has-background"),
    ] {
        let out = convert(&block_p(
            &format!(r#""style":{{"elements":{{"link":{{"color":{{"text":"{value}"}}}}}}}}"#),
            class,
            "see <a href=\"/x\">this</a>",
        ));
        assert_eq!(
            colored(&out.tree.blocks).last(),
            Some(&pair("this", None)),
            "{value}"
        );
        let note = lost_note(&out).expect("reported");
        assert!(note.contains("text colour in 1 place"), "{value}: {note}");
        let details = format!("{:?}", out.issues);
        assert!(!details.contains("data-fp"), "{details}");
    }
    // With no link in it, nothing was drawn in it.
    let out = convert(&block_p(
        r#""style":{"elements":{"link":{"color":{"text":"var:preset|color|brand"}}}}"#,
        "has-link-color",
        "no link",
    ));
    assert_eq!(lost_note(&out), None);
}

#[test]
fn a_containers_link_colour_is_reported_when_it_holds_a_link() {
    let group = |style: &str, html: &str| {
        convert(&format!(
            "<!-- wp:group {{{style}}} --><div class=\"wp-block-group\"><!-- wp:paragraph -->\
             <p>{html}</p><!-- /wp:paragraph --></div><!-- /wp:group -->"
        ))
    };
    let links = format!(r#""style":{{{ACCENT_LINKS}}}"#);
    let out = group(&links, "see <a href=\"/x\">this</a>");
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("see", None), pair("this", None)]
    );
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place"), "{note}");
    assert_eq!(lost_note(&group(&links, "no link")), None);
    // The same as its text colour: one loss, not two.
    let both = format!(r#""textColor":"accent",{links}"#);
    let out = group(&both, "see <a href=\"/x\">this</a>");
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (accent)"), "{note}");
}

#[test]
fn unset_on_a_link_asks_for_the_colour_around_it() {
    let out = convert("<p style=\"color:#555\"><a href=\"/x\" style=\"color:unset\">go</a></p>");
    assert_eq!(colored(&out.tree.blocks), [pair("go", Some("#555555"))]);
}
