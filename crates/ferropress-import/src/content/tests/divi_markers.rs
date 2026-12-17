//! Divi pages with block-editor markers left in them (`content::divi::markers`): read as
//! Divi content, while bodies whose blocks only mention or hold a section convert as they
//! did before.

use super::*;
use crate::content::version::{DIVI_PAGE_MISREAD, Summary, earlier_codes};

/// The issue's page: a text module whose markers are left from the block editor, then a
/// row of an image and a button.
const RELEASES: &str = "[et_pb_section fb_built=\"1\"][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]<p><!-- wp:heading {\"level\":1} --></p>\n<h1>Releases<!-- /wp:heading --></h1>\n<p><!-- /wp:paragraph --></p>[/et_pb_text][/et_pb_column][/et_pb_row][et_pb_row column_structure=\"1_2,1_2\"][et_pb_column type=\"1_2\"][et_pb_image src=\"https://www.example.org/wp-content/uploads/2024/03/dog.png\"][/et_pb_image][/et_pb_column][et_pb_column type=\"1_2\"][et_pb_button button_url=\"https://example.com/\" button_text=\"Read\"][/et_pb_button][/et_pb_column][/et_pb_row][/et_pb_section]";

/// A body converted as converter 11 did: block markers anywhere make it block-editor
/// markup.
fn as_before(fx: &Fixture, content: &str) -> Converted {
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Fake,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 1,
        footnotes: None,
        styles: &NoStyles,
    };
    let mut conv = Converter::new(&ctx);
    let blocks = if gutenberg::has_blocks(content) {
        let mut out = Vec::new();
        for block in &gutenberg::parse(content) {
            conv.map_block(block, &mut out);
        }
        out
    } else {
        conv.classic(content)
    };
    conv.finish(blocks)
}

/// The blocks, their uids blanked, and the codes.
fn outcome(c: &Converted) -> (Vec<Block>, Vec<&'static str>) {
    fn blank(blocks: &[Block]) -> Vec<Block> {
        blocks
            .iter()
            .map(|b| Block {
                uid: String::new(),
                children: blank(&b.children),
                ..b.clone()
            })
            .collect()
    }
    (blank(&c.tree.blocks), codes(c))
}

/// Every word of text in the blocks, and every button's label, depth first.
fn words(blocks: &[Block]) -> String {
    let mut out = String::new();
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph { runs, .. } | BlockKind::Heading { runs, .. } => {
                out.push_str(&text(runs));
                out.push(' ');
            }
            BlockKind::Button { label, .. } => {
                out.push_str(label);
                out.push(' ');
            }
            _ => {}
        }
        out.push_str(&words(&b.children));
    }
    out
}

#[test]
fn the_issues_page_is_a_heading_then_two_columns() {
    let fx = Fixture::new();
    let out = fx.convert_str(RELEASES, 1);
    assert!(out.divi);
    let blocks = &out.tree.blocks;
    assert_eq!(kinds(blocks), ["h", "layout"], "{blocks:#?}");
    let BlockKind::Heading { level, runs, .. } = &blocks[0].kind else {
        unreachable!()
    };
    assert_eq!((*level, text(runs).as_str()), (1, "Releases"));
    let cells: Vec<_> = blocks[1]
        .children
        .iter()
        .map(|c| kinds(&c.children))
        .collect();
    assert_eq!(cells, [["img"], ["button"]]);
    assert_eq!(words(blocks).trim(), "Releases Read");
    assert!(codes(&out).is_empty(), "{:?}", out.issues);

    // Converter 11 lost it, and a re-run says so.
    let now = Summary::of(&out);
    assert!(now.holds_divi_markers);
    assert!(earlier_codes(11, &now, None).contains(DIVI_PAGE_MISREAD));
    assert!(!earlier_codes(12, &now, None).contains(DIVI_PAGE_MISREAD));
    let before = as_before(&fx, RELEASES);
    assert!(codes(&before).contains(&"shortcode_dropped"));
    assert!(words(&before.tree.blocks).contains("[/et_pb"));
}

#[test]
fn bodies_whose_blocks_mention_or_hold_a_section_convert_as_before() {
    let fx = Fixture::new();
    let section = "[et_pb_section][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]<p>Hi</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]";
    let marked = "[et_pb_section][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]<!-- wp:paragraph --><p>Hi</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]";
    for body in [
        // The placeholder block Divi wraps its content in, with markers in its modules too.
        format!("<!-- wp:divi/placeholder -->{section}<!-- /wp:divi/placeholder -->"),
        format!("<!-- wp:divi/placeholder -->{marked}<!-- /wp:divi/placeholder -->"),
        // A block-editor body that mentions a section in its blocks.
        "<!-- wp:paragraph --><p>A Divi page starts with [et_pb_section].</p><!-- /wp:paragraph -->".to_owned(),
        format!("<!-- wp:paragraph --><p>Like this: {section}</p><!-- /wp:paragraph -->"),
        format!("<!-- wp:code --><pre class=\"wp-block-code\"><code>{marked}</code></pre><!-- /wp:code -->"),
        format!("<!-- wp:shortcode -->{marked}<!-- /wp:shortcode -->"),
        format!("<!-- wp:html --><div>{marked}</div><!-- /wp:html -->"),
        "<!-- wp:paragraph --><p>Open with [et_pb_section]</p><!-- /wp:paragraph --><!-- wp:paragraph --><p>and close with [/et_pb_section].</p><!-- /wp:paragraph -->".to_owned(),
        // Escaped, it is text.
        "<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->[[et_pb_section]]<!-- /wp:paragraph -->".to_owned(),
        "[[et_pb_section]]<p>Hi</p><!-- wp:paragraph --><p>x</p>[[/et_pb_section]]".to_owned(),
        // Neither markers nor sections; and sections with no markers.
        "<p>Plain.</p>\n\nText.".to_owned(),
        section.to_owned(),
        // Sections, and whole blocks between them, as before.
        format!("<!-- wp:paragraph --><p>Before</p><!-- /wp:paragraph -->{section}<!-- wp:heading --><h2>Between</h2><!-- /wp:heading -->{section}"),
    ] {
        let now = fx.convert_str(&body, 1);
        assert_eq!(outcome(&now), outcome(&as_before(&fx, &body)), "{body}");
        assert_eq!(now.divi, as_before(&fx, &body).divi, "{body}");
        assert!(!now.divi_markers, "{body}");
    }
}

#[test]
fn markers_in_odd_places_are_left_over() {
    let fx = Fixture::new();
    let s = |text: &str| {
        format!(
            "[et_pb_section][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]<p>{text}</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]"
        )
    };
    let (a, b) = (s("A"), s("B"));
    let p = "<!-- wp:paragraph -->";
    let end = "<!-- /wp:paragraph -->";
    for body in [
        // Unbalanced, or closing only, inside the modules.
        s(&format!("A{p}")),
        s(&format!("{end}A{end}")),
        // Before the first section, between them, after the last.
        format!("{p}{a}{b}"),
        format!("{a}{p}\n\n{b}"),
        format!("{a}{end}{b}"),
        format!("{a}{b}{p}"),
        format!("{p}\n{a}{b}\n{end}"),
        // A pair across a section's tag.
        format!(
            "{p}<p>A</p>[et_pb_section]{end}[et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]<p>B</p>[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]"
        ),
    ] {
        let out = fx.convert_str(&body, 1);
        assert!(out.divi, "{body}");
        assert!(codes(&out).is_empty(), "{body}: {:?}", out.issues);
        assert!(
            kinds(&out.tree.blocks).iter().all(|k| *k == "p"),
            "{body}: {:#?}",
            out.tree.blocks
        );
        let found = words(&out.tree.blocks);
        assert!(
            found.contains('A') || found.contains('B'),
            "{body}: {found}"
        );
        assert!(!found.contains('['), "{body}: {found}");
    }
    // Whole blocks between sections stay blocks; a closer between them was always nothing.
    let body = format!(
        "{a}{end}<!-- wp:image {{\"id\":21}} --><figure class=\"wp-block-image\"><img src=\"https://www.example.org/wp-content/uploads/2024/03/dog-300x200.png\" alt=\"Dog\" class=\"wp-image-21\"/></figure><!-- /wp:image -->{b}"
    );
    let out = fx.convert_str(&body, 1);
    assert_eq!(kinds(&out.tree.blocks), ["p", "img", "p"]);
    assert!(!out.divi_markers);
}

#[test]
fn a_marker_in_a_module_leaves_its_content_whole() {
    let fx = Fixture::new();
    let module = |html: &str| {
        format!(
            "[et_pb_section][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]{html}[/et_pb_text][/et_pb_column][/et_pb_row][/et_pb_section]<!-- /wp:paragraph -->"
        )
    };
    // Markers on lines of their own leave no empty paragraphs, nor breaks in the text.
    let out = fx.convert_str(
        &module("<!-- wp:paragraph -->\n<p>One</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:paragraph -->\nTwo\n<!-- /wp:paragraph -->\n\n<!-- wp:heading -->\n<h2 class=\"wp-block-heading\">Three</h2>\n<!-- /wp:heading -->"),
        1,
    );
    assert_eq!(
        kinds(&out.tree.blocks),
        ["p", "p", "h"],
        "{:#?}",
        out.tree.blocks
    );
    assert_eq!(words(&out.tree.blocks), "One Two Three ");

    // An embed and an image inside a marker pair.
    let out = fx.convert_str(
        &module("<!-- wp:embed {\"url\":\"https://www.youtube.com/watch?v=abc\",\"providerNameSlug\":\"youtube\"} -->\n<figure class=\"wp-block-embed is-provider-youtube wp-block-embed-youtube\"><div class=\"wp-block-embed__wrapper\">\nhttps://www.youtube.com/watch?v=abc\n</div></figure>\n<!-- /wp:embed -->\n\n<!-- wp:image {\"id\":21} -->\n<figure class=\"wp-block-image\"><img src=\"https://www.example.org/wp-content/uploads/2024/03/dog-300x200.png\" alt=\"Dog\" class=\"wp-image-21\"/></figure>\n<!-- /wp:image -->"),
        1,
    );
    assert_eq!(
        kinds(&out.tree.blocks),
        ["embed", "img"],
        "{:#?}",
        out.tree.blocks
    );
    let BlockKind::Embed { provider, url } = &out.tree.blocks[0].kind else {
        unreachable!()
    };
    assert_eq!(
        (provider.as_str(), url.as_str()),
        ("youtube", "https://www.youtube.com/watch?v=abc")
    );
    let BlockKind::Image { media, .. } = &out.tree.blocks[1].kind else {
        unreachable!()
    };
    assert_eq!(media, "aaaa0021");
    assert!(codes(&out).is_empty(), "{:?}", out.issues);

    // A self-closing block shows where it stood: a reusable block, inside a paragraph too.
    let out = fx.convert_str(
        &module("<p>Before<!-- wp:block {\"ref\":40} /-->after</p><!-- wp:latest-posts /-->"),
        1,
    );
    assert_eq!(words(&out.tree.blocks), "Before Safe travels! after ");
    assert_eq!(codes(&out), ["block_unsupported"]);
}
