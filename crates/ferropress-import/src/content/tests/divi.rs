//! Divi 4 Builder bodies (`content::divi`), on the synthetic `divi.wxr` export: sections,
//! rows and columns → layouts and cells, modules → blocks, and what is reported.

use super::*;
use crate::content::version::{DIVI_FLATTENED, Summary, earlier_codes};
use crate::content::{CARD, Styles};

const DIVI: &str = include_str!("../../../tests/fixtures/divi.wxr");

/// What an import of `divi.wxr` made: the picture, and the two pages at their paths.
struct Imported;

impl Resolve for Imported {
    fn media(&self, attachment: u64) -> Option<String> {
        (attachment == 310).then(|| "cccc0310".to_owned())
    }
    fn upload(&self, _file: &str) -> Option<String> {
        None
    }
    fn item_path(&self, item: u64) -> Option<String> {
        match item {
            301 => Some("/welcome".to_owned()),
            302 => Some("/how-we-walk".to_owned()),
            _ => None,
        }
    }
}

/// A theme declaring `card` for cells and layouts.
struct Cards;
impl Styles for Cards {
    fn declares(&self, name: &str, kind: &str) -> bool {
        name == CARD && matches!(kind, "cell" | "layout")
    }
}

fn convert_divi(fx: &Fixture, body: &str, styles: &dyn Styles) -> Converted {
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Imported,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 301,
        footnotes: None,
        styles,
    };
    let out = convert(body, &ctx);
    out.tree.validate().expect("a converted tree is valid");
    out
}

fn item(fx: &Fixture, id: u64) -> String {
    fx.export
        .items
        .iter()
        .find(|i| i.id == id)
        .unwrap()
        .content
        .clone()
}

fn align(b: &Block) -> Option<&str> {
    match &b.kind {
        BlockKind::Paragraph { align, .. } | BlockKind::Heading { align, .. } => align.as_deref(),
        other => panic!("not text: {other:#?}"),
    }
}

fn runs_text(b: &Block) -> String {
    match &b.kind {
        BlockKind::Paragraph { runs, .. } | BlockKind::Heading { runs, .. } => text(runs),
        other => panic!("not text: {other:#?}"),
    }
}

fn sizes(layout: &Block) -> Vec<Option<&str>> {
    layout
        .children
        .iter()
        .map(|c| match &c.kind {
            BlockKind::Cell { size, .. } => size.as_deref(),
            other => panic!("not a cell: {other:#?}"),
        })
        .collect()
}

#[test]
fn the_front_page_becomes_a_title_and_a_row_of_three_cards() {
    let fx = Fixture::from_wxr(DIVI);
    let out = convert_divi(&fx, &item(&fx, 301), &NoStyles);
    assert!(out.divi);
    let blocks = &out.tree.blocks;
    // The one-column title row is its content; the cards row a layout.
    assert_eq!(kinds(blocks), ["h", "p", "layout"], "{blocks:#?}");
    assert_eq!(runs_text(&blocks[0]), "Walk the long way round");
    assert_eq!(align(&blocks[0]), Some("center"));
    assert_eq!(align(&blocks[1]), Some("center"));
    let row = &blocks[2];
    // `make_equal`: the cards stretch to one height.
    let BlockKind::Layout {
        align: row_align, ..
    } = &row.kind
    else {
        unreachable!()
    };
    assert_eq!(*row_align, None);
    assert_eq!(sizes(row), [None, None, None]);
    let expected = [
        ("Plan", "https://divi.example.org/plan/", false),
        ("Pack", "/packing/", false),
        ("Go", "mailto:hello@divi.example.org", true),
    ];
    for (card, (title, href, new_window)) in row.children.iter().zip(expected) {
        assert_eq!(kinds(&card.children), ["h", "img", "p", "button"]);
        assert_eq!(card.style, None);
        let BlockKind::Heading { level, .. } = &card.children[0].kind else {
            unreachable!()
        };
        assert_eq!(*level, 3);
        assert_eq!(runs_text(&card.children[0]), title);
        assert_eq!(align(&card.children[0]), Some("center"));
        let BlockKind::Image { media, alt, .. } = &card.children[1].kind else {
            unreachable!()
        };
        assert_eq!((media.as_str(), alt.as_str()), ("cccc0310", "Green hills"));
        assert_eq!(align(&card.children[2]), Some("justify"));
        let BlockKind::Button {
            href: to,
            align: at,
            new_window: nw,
            ..
        } = &card.children[3].kind
        else {
            unreachable!()
        };
        assert_eq!(
            (to.as_str(), at.as_deref(), *nw),
            (href, Some("center"), new_window)
        );
    }
    // No theme style: each card's box is reported; the rest of the design once.
    assert_eq!(
        codes(&out),
        [
            "style_dropped",
            "style_dropped",
            "style_dropped",
            "divi_design_dropped"
        ]
    );
    assert!(
        out.issues[0].message.starts_with(
            "a Divi column's look (its background, radius, shadow) was not kept: the active \
             theme declares no matching block style for a cell (in a layout: column 1 of 3)"
        ),
        "{}",
        out.issues[0].message
    );
    let design = out.issues[3].detail.as_deref().unwrap();
    for name in [
        "background_color",
        "button_bg_color",
        "custom_button",
        "custom_padding",
        "header_font",
        "max_width",
        "text_font_size",
    ] {
        assert!(design.split(", ").any(|d| d == name), "{name}: {design}");
    }
    for name in [
        "_builder_version",
        "global_colors_info",
        "text_orientation",
        "column_structure",
        "border_radii",
        "box_shadow_style",
        "button_text",
    ] {
        assert!(!design.split(", ").any(|d| d == name), "{name}: {design}");
    }
}

#[test]
fn boxed_columns_become_cards_under_a_theme_that_has_them() {
    let fx = Fixture::from_wxr(DIVI);
    let out = convert_divi(&fx, &item(&fx, 301), &Cards);
    let row = &out.tree.blocks[2];
    assert!(
        row.children
            .iter()
            .all(|c| c.style.as_deref() == Some(CARD))
    );
    // The row itself has no box.
    assert_eq!(row.style, None);
    assert_eq!(codes(&out), ["divi_design_dropped"]);
}

#[test]
fn a_mixed_page_keeps_its_structure_and_reports_what_it_loses() {
    let fx = Fixture::from_wxr(DIVI);
    let out = convert_divi(&fx, &item(&fx, 302), &NoStyles);
    assert!(out.divi);
    let blocks = &out.tree.blocks;
    assert_eq!(kinds(blocks), ["p", "layout", "layout"], "{blocks:#?}");
    assert_eq!(
        runs_text(&blocks[0]),
        "A word before the builder's first section."
    );

    // The specialty section: two equal halves, the first holding an inner row.
    let specialty = &blocks[1];
    assert_eq!(sizes(specialty), [None, None]);
    let left = &specialty.children[0].children;
    assert_eq!(kinds(left), ["layout"]);
    let blurbs = &left[0].children;
    assert_eq!(kinds(&blurbs[0].children), ["img", "h", "p"]);
    let BlockKind::Image { href, .. } = &blurbs[0].children[0].kind else {
        unreachable!()
    };
    assert_eq!(href.as_deref(), Some("/maps/"));
    let BlockKind::Heading { level, runs, .. } = &blurbs[0].children[1].kind else {
        unreachable!()
    };
    assert_eq!((*level, runs[0].href.as_deref()), (3, Some("/maps/")));
    assert_eq!(align(&blurbs[0].children[1]), Some("center"));
    // An icon blurb: no picture, the default h4.
    assert_eq!(kinds(&blurbs[1].children), ["h", "p"]);
    let BlockKind::Heading { level, .. } = &blurbs[1].children[0].kind else {
        unreachable!()
    };
    assert_eq!(*level, 4);
    let right = &specialty.children[1].children;
    assert_eq!(kinds(right), ["h", "p", "hr", "p"]);
    assert_eq!(align(&right[0]), Some("right"));
    // Another plugin's shortcode in a text module: removed as anywhere else.
    assert_eq!(
        runs_text(&right[1]).trim(),
        "Because the slow way shows you more."
    );
    // The testimonial's text is kept.
    assert_eq!(runs_text(&right[3]), "The best week of my year.");

    // A 1/2 1/4 1/4 row.
    let row = &blocks[2];
    assert_eq!(sizes(row), [Some("2fr"), Some("1fr"), Some("1fr")]);
    // Columns as tall as their content.
    let BlockKind::Layout {
        align: row_align, ..
    } = &row.kind
    else {
        unreachable!()
    };
    assert_eq!(row_align.as_deref(), Some("start"));
    assert_eq!(kinds(&row.children[1].children), ["p"]);
    assert_eq!(
        runs_text(&row.children[1].children[0]),
        "Opening hours\n9 to 5"
    );
    // The space-only divider; the hidden module and the form are gone.
    assert_eq!(kinds(&row.children[2].children), ["spacer"]);

    let found = codes(&out);
    for code in [
        "shortcode_dropped",
        "divi_module_dropped",
        "custom_html_converted",
        "element_dropped",
        "divi_hidden_dropped",
        "form_found",
        "divi_design_dropped",
    ] {
        assert_eq!(
            found.iter().filter(|c| **c == code).count(),
            1,
            "{code}: {found:?}"
        );
    }
    let testimonial = out
        .issues
        .iter()
        .find(|i| i.code == "divi_module_dropped")
        .unwrap();
    assert!(
        testimonial.message.starts_with(
            "the Divi testimonial module has no Ferropress counterpart: its text was kept"
        ),
        "{}",
        testimonial.message
    );
    let form = out.issues.iter().find(|i| i.code == "form_found").unwrap();
    assert!(
        form.message
            .contains("a form made by Divi (\"Write to us\")"),
        "{}",
        form.message
    );
}

#[test]
fn a_body_without_a_section_is_not_divi() {
    let fx = Fixture::from_wxr(DIVI);
    let out = convert_divi(&fx, &item(&fx, 303), &NoStyles);
    assert!(!out.divi);
    assert_eq!(kinds(&out.tree.blocks), ["p", "p"]);
    assert_eq!(codes(&out), ["shortcode_dropped"]);
    assert_eq!(
        runs_text(&out.tree.blocks[1]),
        "A Divi page starts with the shortcode written here as [et_pb_section]."
    );
    // A lone module outside a section is any plugin's shortcode.
    let out = convert_divi(&fx, "[et_pb_text]<p>Hi</p>[/et_pb_text]", &NoStyles);
    assert!(!out.divi);
    assert_eq!(codes(&out), ["shortcode_dropped"]);
}

#[test]
fn rows_a_layout_cant_hold_flatten() {
    let fx = Fixture::from_wxr(DIVI);
    // A module beside the columns.
    let stray = "[et_pb_section][et_pb_row][et_pb_column type=\"1_2\"][et_pb_text]<p>A</p>[/et_pb_text][/et_pb_column][et_pb_text]<p>B</p>[/et_pb_text][et_pb_column type=\"1_2\"][et_pb_text]<p>C</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]";
    let out = convert_divi(&fx, stray, &NoStyles);
    assert_eq!(kinds(&out.tree.blocks), ["p", "p", "p"]);
    assert_eq!(codes(&out), ["layout_flattened"]);
    assert!(
        out.issues[0]
            .message
            .contains("it holds modules outside its columns"),
        "{}",
        out.issues[0].message
    );

    // Inside layouts already nested as deep as core allows.
    let row = "<!-- wp:divi/placeholder -->[et_pb_section][et_pb_row column_structure=\"1_2,1_2\"][et_pb_column type=\"1_2\"][et_pb_text]<p>A</p>[/et_pb_text][/et_pb_column][et_pb_column type=\"1_2\"][et_pb_text]<p>B</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]<!-- /wp:divi/placeholder -->";
    let mut body = row.to_owned();
    for _ in 0..ferropress_core::LAYOUT_DEPTH_MAX {
        body = format!(
            "<!-- wp:columns --><div class=\"wp-block-columns\"><!-- wp:column --><div class=\"wp-block-column\">{body}</div><!-- /wp:column --></div><!-- /wp:columns -->"
        );
    }
    let out = convert_divi(&fx, &body, &NoStyles);
    assert_eq!(codes(&out), ["layout_flattened"]);
    assert!(
        out.issues[0]
            .message
            .contains("layouts nest at most 4 deep"),
        "{}",
        out.issues[0].message
    );
    let mut inner = &out.tree.blocks;
    while kinds(inner) == ["layout"] {
        inner = &inner[0].children[0].children;
    }
    assert_eq!(kinds(inner), ["p", "p"]);
}

#[test]
fn design_is_reported_once_per_body() {
    let fx = Fixture::from_wxr(DIVI);
    let one = "<!-- wp:divi/placeholder -->[et_pb_section background_color=\"#000\"][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text text_font=\"Lato\"]<p>A</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]<!-- /wp:divi/placeholder -->";
    let out = convert_divi(&fx, &format!("{one}\n\n{one}"), &NoStyles);
    assert_eq!(kinds(&out.tree.blocks), ["p", "p"]);
    assert_eq!(codes(&out), ["divi_design_dropped"]);
    assert_eq!(
        out.issues[0].detail.as_deref(),
        Some("background_color, text_font")
    );
    // A body with nothing but content and bookkeeping reports nothing.
    let plain = "[et_pb_section fb_built=\"1\" _builder_version=\"4.27.4\"][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text text_orientation=\"left\"]<p>A</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]";
    let out = convert_divi(&fx, plain, &NoStyles);
    assert!(out.issues.is_empty(), "{:?}", out.issues);
}

#[test]
fn a_converter_before_8_flattened_a_divi_body() {
    let fx = Fixture::from_wxr(DIVI);
    let now = Summary::of(&convert_divi(&fx, &item(&fx, 301), &NoStyles));
    assert!(now.holds_divi);
    for version in 0..8 {
        assert!(
            earlier_codes(version, &now, None).contains(DIVI_FLATTENED),
            "{version}"
        );
    }
    assert!(!earlier_codes(8, &now, None).contains(DIVI_FLATTENED));
    let plain = Summary::of(&convert_divi(&fx, &item(&fx, 303), &NoStyles));
    assert!(!earlier_codes(7, &plain, None).contains(DIVI_FLATTENED));
}

#[test]
fn a_comment_is_never_read_as_divi() {
    let fx = Fixture::from_wxr(DIVI);
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Imported,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 301,
        footnotes: None,
        styles: &NoStyles,
    };
    let out = convert_classic(
        "[et_pb_section][et_pb_row][et_pb_column][et_pb_text]Hi[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]",
        &ctx,
    );
    assert!(!out.divi);
    assert!(codes(&out).iter().all(|c| *c == "shortcode_dropped"));
}

#[test]
fn a_hidden_module_between_columns_leaves_the_row_a_layout() {
    let fx = Fixture::from_wxr(DIVI);
    let body = "[et_pb_section][et_pb_row][et_pb_column type=\"1_2\"][et_pb_text]<p>A</p>[/et_pb_text][/et_pb_column][et_pb_text disabled_on=\"on|on|on\"]<p>Gone</p>[/et_pb_text][et_pb_column type=\"1_2\"][et_pb_text]<p>B</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]";
    let out = convert_divi(&fx, body, &NoStyles);
    assert_eq!(kinds(&out.tree.blocks), ["layout"]);
    assert_eq!(codes(&out), ["divi_hidden_dropped"]);
}

#[test]
fn an_empty_button_or_image_is_reported_and_a_label_is_text() {
    let fx = Fixture::from_wxr(DIVI);
    let body = "[et_pb_section][et_pb_row][et_pb_column type=\"4_4\"][et_pb_button button_url=\"/a\"][/et_pb_button][et_pb_image alt=\"x\"][/et_pb_image][et_pb_button button_url=\"/b\" button_text=\"Tom &amp; Jerry&#8217;s\"][/et_pb_button][/et_pb_column][/et_pb_row][/et_pb_section]";
    let out = convert_divi(&fx, body, &NoStyles);
    assert_eq!(kinds(&out.tree.blocks), ["button"]);
    let BlockKind::Button { label, .. } = &out.tree.blocks[0].kind else {
        unreachable!()
    };
    assert_eq!(label, "Tom & Jerry\u{2019}s");
    assert_eq!(codes(&out), ["element_dropped", "element_dropped"]);
    assert_eq!(
        out.issues[0].message,
        "a Divi button with no label was removed"
    );
    assert_eq!(
        out.issues[1].message,
        "a Divi image with no picture was removed"
    );
}
