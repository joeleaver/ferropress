//! The 0.6.0 blocks' HTML: figures (caption, alignment, link, width), galleries,
//! separators and line breaks.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::{RenderMode, render};

fn run(text: &str, marks: &[&str], href: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: href.map(str::to_owned),
        new_window: false,
        color: None,
    }
}

fn block(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: "u".to_owned(),
        kind,
        children,
        style: None,
    }
}

fn html(blocks: Vec<Block>) -> String {
    render(&BlockTree::from_blocks(blocks), RenderMode::Publish).into_string()
}

fn image(
    caption: Vec<InlineRun>,
    align: Option<&str>,
    href: Option<&str>,
    width: Option<u32>,
) -> BlockKind {
    BlockKind::Image {
        media: "m1".to_owned(),
        alt: "A \"view\"".to_owned(),
        caption,
        align: align.map(str::to_owned),
        href: href.map(str::to_owned),
        width,
    }
}

#[test]
fn a_figure_has_its_alignment_link_width_and_caption() {
    let out = html(vec![block(
        image(
            vec![
                run("Taken <here>", &[], None),
                run("\nby me", &["italic"], Some("https://example.com/me")),
            ],
            Some("left"),
            Some("https://example.com/full.jpg?a=1&b=2"),
            Some(300),
        ),
        vec![],
    )]);
    assert_eq!(
        out,
        "<figure class=\"fp-image fp-align-left\">\
         <a href=\"https://example.com/full.jpg?a=1&amp;b=2\">\
         <img data-media-id=\"m1\" alt=\"A &quot;view&quot;\" loading=\"lazy\" width=\"300\"></a>\
         <figcaption>Taken &lt;here&gt;\
         <a href=\"https://example.com/me\"><em><br>by me</em></a></figcaption></figure>"
    );
}

#[test]
fn a_plain_image_leaves_every_optional_part_out() {
    assert_eq!(
        html(vec![block(image(vec![], None, None, None), vec![])]),
        "<figure class=\"fp-image\"><img data-media-id=\"m1\" alt=\"A &quot;view&quot;\" \
         loading=\"lazy\"></figure>"
    );
}

#[test]
fn every_alignment_is_a_class() {
    for a in ferropress_core::IMAGE_ALIGNMENTS {
        let out = html(vec![block(image(vec![], Some(a), None, None), vec![])]);
        assert!(
            out.starts_with(&format!("<figure class=\"fp-image fp-align-{a}\">")),
            "{out}"
        );
    }
}

#[test]
fn values_the_renderer_cant_trust_are_left_out() {
    // A hand-stored tree (`validate` refuses these on save): an unknown alignment
    // must never reach the class attribute, an unsafe link never becomes an anchor,
    // and a width out of range is not emitted.
    for (align, href, width) in [
        (Some("left\" onload=\"x"), None, None),
        (None, Some("javascript:alert(1)"), None),
        (None, Some(""), None),
        (None, None, Some(0)),
        (None, None, Some(1_000_000)),
    ] {
        let out = html(vec![block(image(vec![], align, href, width), vec![])]);
        assert_eq!(
            out,
            "<figure class=\"fp-image\"><img data-media-id=\"m1\" alt=\"A &quot;view&quot;\" \
             loading=\"lazy\"></figure>",
            "{align:?} {href:?} {width:?}"
        );
    }
}

#[test]
fn a_gallery_is_a_figure_of_figures_with_its_columns() {
    let out = html(vec![block(
        BlockKind::Gallery { columns: Some(3) },
        vec![
            block(image(vec![run("one", &[], None)], None, None, None), vec![]),
            // Not an image: left out of the grid rather than breaking it.
            block(
                BlockKind::Paragraph {
                    runs: vec![run("stray", &[], None)],
                    align: None,
                    font_size: None,
                },
                vec![],
            ),
            block(image(vec![], None, Some("/about/"), None), vec![]),
        ],
    )]);
    assert_eq!(
        out,
        "<figure class=\"fp-gallery\" data-columns=\"3\">\
         <figure class=\"fp-image\"><img data-media-id=\"m1\" alt=\"A &quot;view&quot;\" \
         loading=\"lazy\"><figcaption>one</figcaption></figure>\
         <figure class=\"fp-image\"><a href=\"/about/\"><img data-media-id=\"m1\" \
         alt=\"A &quot;view&quot;\" loading=\"lazy\"></a></figure></figure>"
    );
}

#[test]
fn a_gallery_without_columns_or_images() {
    let one = || block(image(vec![], None, None, None), vec![]);
    assert!(
        html(vec![block(
            BlockKind::Gallery { columns: None },
            vec![one()]
        )])
        .starts_with("<figure class=\"fp-gallery\"><figure")
    );
    // Out of range: no attribute rather than a grid the theme has no rule for.
    assert!(
        html(vec![block(
            BlockKind::Gallery { columns: Some(40) },
            vec![one()]
        )])
        .starts_with("<figure class=\"fp-gallery\"><figure")
    );
    assert_eq!(
        html(vec![block(BlockKind::Gallery { columns: Some(2) }, vec![])]),
        ""
    );
}

#[test]
fn a_separator_is_a_rule() {
    assert_eq!(html(vec![block(BlockKind::Separator {}, vec![])]), "<hr>");
}

#[test]
fn a_line_break_is_br_after_escaping_in_every_prose_block() {
    let runs = || vec![run("a<b\nc", &[], None), run("d\ne", &["bold"], None)];
    let br = "a&lt;b<br>c<strong>d<br>e</strong>";
    assert_eq!(
        html(vec![
            block(
                BlockKind::Paragraph {
                    runs: runs(),
                    align: None,
                    font_size: None
                },
                vec![]
            ),
            block(
                BlockKind::Heading {
                    level: 2,
                    runs: runs(),
                    align: None,
                    font_size: None
                },
                vec![]
            ),
            block(BlockKind::Quote { runs: runs() }, vec![]),
        ]),
        format!("<p>{br}</p><h2>{br}</h2><blockquote>{br}</blockquote>")
    );
    // A code block keeps its newlines as they are: `<pre>` shows them.
    assert_eq!(
        html(vec![block(
            BlockKind::Code {
                language: None,
                source: "a\nb".to_owned()
            },
            vec![]
        )]),
        "<pre><code>a\nb</code></pre>"
    );
}

fn embed(provider: &str, url: &str) -> Block {
    block(
        BlockKind::Embed {
            provider: provider.to_owned(),
            url: url.to_owned(),
        },
        Vec::new(),
    )
}

#[test]
fn a_kindle_card_is_its_frame() {
    let out = html(vec![embed(
        "kindle",
        "https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline",
    )]);
    assert_eq!(
        out,
        "<div class=\"fp-embed fp-embed-frame\" data-provider=\"kindle\">\
         <iframe src=\"https://read.amazon.com/kp/card?asin=B00EXAMPLE&amp;preview=inline\" \
         width=\"336\" height=\"550\" style=\"max-width:100%;border:0\" \
         sandbox=\"allow-scripts allow-same-origin allow-popups\" loading=\"lazy\" \
         title=\"Kindle Instant Preview\"></iframe></div>"
    );
}

#[test]
fn a_kindle_card_shows_only_its_own_parameters() {
    // Imported before cards were named `kindle`, with an affiliate tag and an
    // attribute-breaking extra: the card shows, rebuilt from asin and preview alone.
    let out = html(vec![embed(
        "read.amazon.com",
        "https://read.amazon.com/kp/card?asin=B0X&tag=a-20&x=%22%3E%3Cscript%3E",
    )]);
    assert!(
        out.contains("src=\"https://read.amazon.com/kp/card?asin=B0X\""),
        "{out}"
    );
    assert!(!out.contains("tag=") && !out.contains("%3Cscript"), "{out}");
}

#[test]
fn a_look_alike_host_stays_a_link() {
    let url = "https://read.amazon.com.example.net/kp/card?asin=B0X";
    let out = html(vec![embed("kindle", url)]);
    assert!(!out.contains("<iframe"), "{out}");
    assert!(out.contains(&format!("<a href=\"{url}\"")), "{out}");
}

#[test]
fn a_paragraphs_or_headings_font_size_is_a_class_beside_its_alignment() {
    let p = |align: Option<&str>, size: &str| {
        block(
            BlockKind::Paragraph {
                runs: vec![run("Hi", &[], None)],
                align: align.map(str::to_owned),
                font_size: Some(size.to_owned()),
            },
            vec![],
        )
    };
    let h = block(
        BlockKind::Heading {
            level: 2,
            runs: vec![run("Rooms", &[], None)],
            align: None,
            font_size: Some("x-large".to_owned()),
        },
        vec![],
    );
    assert_eq!(
        html(vec![
            p(None, "medium"),
            p(Some("center"), "2xl"),
            h,
            // Not a size's name (refused on save): no class, no markup of its own.
            p(None, "big\"><script>"),
        ]),
        "<p class=\"fp-size-medium\">Hi</p><p class=\"fp-text-center fp-size-2xl\">Hi</p>\
         <h2 class=\"fp-size-x-large\">Rooms</h2><p>Hi</p>"
    );
}

#[test]
fn a_paragraphs_or_headings_alignment_is_a_text_class() {
    let p = |align: Option<&str>| {
        block(
            BlockKind::Paragraph {
                runs: vec![run("Hi", &[], None)],
                align: align.map(str::to_owned),
                font_size: None,
            },
            vec![],
        )
    };
    let h = block(
        BlockKind::Heading {
            level: 3,
            runs: vec![run("Cards", &[], None)],
            align: Some("center".to_owned()),
            font_size: None,
        },
        vec![],
    );
    assert_eq!(
        html(vec![p(None), p(Some("justify")), h]),
        "<p>Hi</p><p class=\"fp-text-justify\">Hi</p><h3 class=\"fp-text-center\">Cards</h3>"
    );
    // A value core refuses is left out rather than written into the class.
    assert_eq!(html(vec![p(Some("x\" onclick=\"y"))]), "<p>Hi</p>");
}
