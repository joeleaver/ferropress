use std::collections::HashMap;

use ferropress_core::{Block, BlockKind, InlineRun};

use super::*;
use crate::media::AttachmentFiles;
use crate::wxr::{self, Export};

mod buttons;
mod divi;
mod divi_markers;
mod embeds;
mod enlarge;
mod external;
mod font_size;
mod font_size_everywhere;
mod font_size_inside;
mod forms;
mod layout;
mod lightbox;
mod link_color;
mod links;
mod media_text;
mod more;
mod nesting;
mod picture;
mod pixels;
mod styles;
mod text_align;
mod text_color;
mod text_look;
mod version;

const SAMPLE: &str = include_str!("../../tests/fixtures/sample.wxr");

/// What a test import made: attachments 20 and 21 imported, posts 11 and 12 at
/// their new paths, nothing else.
struct Fake;

impl Resolve for Fake {
    fn media(&self, attachment: u64) -> Option<String> {
        matches!(attachment, 20 | 21).then(|| format!("aaaa00{attachment}"))
    }
    fn upload(&self, _file: &str) -> Option<String> {
        None
    }
    fn item_path(&self, item: u64) -> Option<String> {
        match item {
            11 => Some("/about".to_owned()),
            12 => Some("/packing-list".to_owned()),
            _ => None,
        }
    }
}

struct Fixture {
    export: Export,
    urls: UrlIndex,
    attachments: HashMap<u64, AttachmentInfo>,
    reusable: HashMap<u64, String>,
}

impl Fixture {
    fn new() -> Self {
        Self::from_wxr(SAMPLE)
    }

    /// The fixture of another export.
    fn from_wxr(src: &str) -> Self {
        let export = wxr::parse(src).unwrap();
        let files: Vec<_> = export
            .items
            .iter()
            .filter(|i| i.post_type == "attachment")
            .map(|i| AttachmentFiles::from_item(i).0)
            .collect();
        let urls = UrlIndex::build(&export, &files);
        let attachments = export
            .items
            .iter()
            .filter(|i| i.post_type == "attachment")
            .map(|i| {
                let info = AttachmentInfo {
                    parent: i.parent,
                    menu_order: i.menu_order,
                    caption: i.excerpt.clone(),
                    alt: i
                        .meta("_wp_attachment_image_alt")
                        .unwrap_or_default()
                        .to_owned(),
                    is_image: true,
                };
                (i.id, info)
            })
            .collect();
        let reusable = export
            .items
            .iter()
            .filter(|i| i.post_type == "wp_block")
            .map(|i| (i.id, i.content.clone()))
            .collect();
        Fixture {
            export,
            urls,
            attachments,
            reusable,
        }
    }

    fn convert_item(&self, id: u64) -> Converted {
        let item = self.export.items.iter().find(|i| i.id == id).unwrap();
        self.convert_str(&item.content, id)
    }

    fn convert_str(&self, content: &str, item: u64) -> Converted {
        self.convert_styled(content, item, &super::NoStyles)
    }

    /// [`Self::convert_str`] under a theme that declares `styles`.
    fn convert_styled(&self, content: &str, item: u64, styles: &dyn super::Styles) -> Converted {
        let ctx = Context {
            urls: &self.urls,
            resolve: &Fake,
            attachments: &self.attachments,
            reusable: &self.reusable,
            item,
            footnotes: None,
            styles,
        };
        let out = convert(content, &ctx);
        out.tree.validate().expect("a converted tree is valid");
        out
    }
}

fn text(runs: &[InlineRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

fn codes(c: &Converted) -> Vec<&'static str> {
    c.issues.iter().map(|i| i.code).collect()
}

fn kinds(blocks: &[Block]) -> Vec<&'static str> {
    blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Paragraph { .. } => "p",
            BlockKind::Heading { .. } => "h",
            BlockKind::Image { .. } => "img",
            BlockKind::Gallery { .. } => "gallery",
            BlockKind::Separator {} => "hr",
            BlockKind::More { .. } => "more",
            BlockKind::Layout { .. } => "layout",
            BlockKind::Cell { .. } => "cell",
            BlockKind::Spacer { .. } => "spacer",
            BlockKind::Button { .. } => "button",
            BlockKind::Quote { .. } => "quote",
            BlockKind::List { .. } => "list",
            BlockKind::Code { .. } => "code",
            BlockKind::Embed { .. } => "embed",
            BlockKind::Custom { .. } => "custom",
            BlockKind::FormField { .. } => "form_field",
            BlockKind::FormSubmit { .. } => "form_submit",
            BlockKind::FormEmbed { .. } => "form_embed",
        })
        .collect()
}

#[test]
fn block_editor_post_maps_block_by_block() {
    let fx = Fixture::new();
    let out = fx.convert_item(10);
    let blocks = &out.tree.blocks;
    assert_eq!(
        kinds(blocks),
        vec![
            "p", "h", "img", "gallery", "p", "list", "quote", "code", "hr", "embed", "p", "p"
        ],
        "{blocks:#?}"
    );

    // Paragraph: marks, rewritten links (a permalink and a `?p=` link), line break.
    let BlockKind::Paragraph { runs, .. } = &blocks[0].kind else {
        unreachable!()
    };
    assert_eq!(
        text(runs),
        "We left at dusk, see about and the old post.\nSecond line."
    );
    assert!(
        runs.iter()
            .any(|r| r.text == "dusk" && r.marks == vec!["bold".to_owned()])
    );
    assert!(runs.iter().any(|r| r.href.as_deref() == Some("/about")));
    assert!(
        runs.iter()
            .any(|r| r.href.as_deref() == Some("/packing-list"))
    );

    let BlockKind::Heading { level, .. } = &blocks[1].kind else {
        unreachable!()
    };
    assert_eq!(*level, 3);

    // Image: attachment from the attributes, wide, width, caption, link to the
    // original file rewritten to the media URL.
    let BlockKind::Image {
        media,
        alt,
        caption,
        align,
        href,
        width,
        enlarge: false,
    } = &blocks[2].kind
    else {
        unreachable!()
    };
    assert_eq!(media, "aaaa0020");
    assert_eq!(alt, "A cat on a seat");
    assert_eq!(text(caption), "The conductor");
    assert_eq!(align.as_deref(), Some("wide"));
    assert_eq!(href.as_deref(), Some("/media/aaaa0020"));
    assert_eq!(*width, Some(640));

    // Gallery: two images, two columns, its caption after it.
    let BlockKind::Gallery {
        columns,
        enlarge: false,
    } = &blocks[3].kind
    else {
        unreachable!()
    };
    assert_eq!(*columns, Some(2));
    assert_eq!(blocks[3].children.len(), 2);
    let BlockKind::Paragraph { runs, .. } = &blocks[4].kind else {
        unreachable!()
    };
    assert_eq!(text(runs), "Fellow travellers");

    // Nested list: the inner list follows its item's block.
    let BlockKind::List { ordered } = &blocks[5].kind else {
        unreachable!()
    };
    assert!(*ordered);
    assert_eq!(kinds(&blocks[5].children), vec!["p", "list", "p"]);

    let BlockKind::Quote { runs } = &blocks[6].kind else {
        unreachable!()
    };
    assert_eq!(text(runs), "All aboard.\n\u{2014} The guard");

    let BlockKind::Code { source, .. } = &blocks[7].kind else {
        unreachable!()
    };
    assert_eq!(source, "let x = 1 < 2;\nprintln!(\"{x}\");");

    let BlockKind::Embed { provider, url } = &blocks[9].kind else {
        unreachable!()
    };
    assert_eq!(
        (provider.as_str(), url.as_str()),
        ("youtube", "https://www.youtube.com/watch?v=abc123")
    );

    // The reusable block is inlined; the plugin block keeps its saved HTML's text.
    let BlockKind::Paragraph { runs, .. } = &blocks[10].kind else {
        unreachable!()
    };
    assert_eq!(text(runs), "Safe travels!");
    let BlockKind::Paragraph { runs, .. } = &blocks[11].kind else {
        unreachable!()
    };
    assert_eq!(text(runs), "Boxed words");

    let codes = codes(&out);
    assert!(
        codes.contains(&"block_unsupported"),
        "latest-posts: {codes:?}"
    );
    assert!(
        codes.contains(&"block_from_html"),
        "acme/fancy-box: {codes:?}"
    );
    // Every uploads file the body names is listed once.
    assert!(out.uploads.len() >= 2, "{:?}", out.uploads);
}

#[test]
fn classic_post_follows_wpautop_and_expands_shortcodes() {
    let fx = Fixture::new();
    let out = fx.convert_item(12);
    let blocks = &out.tree.blocks;
    let BlockKind::Paragraph { runs, .. } = &blocks[0].kind else {
        panic!("{blocks:#?}")
    };
    assert_eq!(text(runs), "First paragraph with a line\nbreak and bold.");

    // [caption] → an image with its caption, alignment, width and link.
    let BlockKind::Image {
        media,
        caption,
        align,
        width,
        href,
        ..
    } = &blocks[1].kind
    else {
        panic!("{blocks:#?}")
    };
    assert_eq!(media, "aaaa0021");
    assert_eq!(text(caption), "Our dog");
    assert_eq!(align.as_deref(), Some("right"));
    assert_eq!(*width, Some(300));
    assert_eq!(href.as_deref(), Some("/media/aaaa0021"));

    // [gallery ids columns link=file].
    let BlockKind::Gallery {
        columns,
        enlarge: false,
    } = &blocks[2].kind
    else {
        panic!("{blocks:#?}")
    };
    assert_eq!(*columns, Some(2));
    assert_eq!(blocks[2].children.len(), 2);
    let BlockKind::Image { caption, href, .. } = &blocks[2].children[1].kind else {
        unreachable!()
    };
    assert_eq!(text(caption), "Our dog");
    assert_eq!(href.as_deref(), Some("/media/aaaa0021"));

    // Table: one paragraph per row.
    let BlockKind::Paragraph { runs, .. } = &blocks[3].kind else {
        panic!("{blocks:#?}")
    };
    assert_eq!(text(runs), "Item | Count");
    assert!(runs[0].marks.contains(&"bold".to_owned()));
    let BlockKind::Paragraph { runs, .. } = &blocks[4].kind else {
        unreachable!()
    };
    assert_eq!(text(runs), "Socks | 3");

    // A lone provider URL autoembeds; an iframe becomes its video's page.
    let embeds: Vec<_> = blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Embed { provider, url } => Some((provider.as_str(), url.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        embeds,
        vec![
            ("vimeo", "https://vimeo.com/123456"),
            ("youtube", "https://www.youtube.com/watch?v=xyz789"),
        ]
    );

    let all_text: Vec<String> = blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => Some(text(runs)),
            _ => None,
        })
        .collect();
    // An unknown enclosing shortcode keeps its content; a bare bracketed word
    // stays; an escaped shortcode shows as text.
    assert!(all_text.contains(&"keep me".to_owned()), "{all_text:?}");
    assert!(
        all_text.contains(&"Text with [brackets] in it and an escaped [gallery].".to_owned()),
        "{all_text:?}"
    );
    assert!(all_text.iter().all(|t| !t.contains("contact-form-7")));
    // The remote image is a link to it.
    assert!(all_text.contains(&"Remote".to_owned()), "{all_text:?}");
    assert_eq!(all_text.last().map(String::as_str), Some("After the fold."));

    let codes = codes(&out);
    for code in [
        "table_flattened",
        "embed_from_iframe",
        "shortcode_dropped",
        "shortcode_kept_as_text",
        "external_image",
    ] {
        assert!(codes.contains(&code), "{code} missing from {codes:?}");
    }
    // Its read-more break is kept, before the text after it.
    assert!(!codes.contains(&"more_dropped"), "{codes:?}");
    let at = out.tree.more_at().expect("the break is kept");
    assert!(at > 0 && at < blocks.len(), "{blocks:#?}");
}

#[test]
fn gallery_without_ids_shows_the_posts_attachments() {
    let fx = Fixture::new();
    // Attachment 21's parent is post 12.
    let out = fx.convert_str("[gallery]", 12);
    let blocks = &out.tree.blocks;
    let BlockKind::Gallery {
        columns,
        enlarge: false,
    } = &blocks[0].kind
    else {
        panic!("{blocks:#?}")
    };
    assert_eq!(*columns, Some(3));
    assert_eq!(blocks[0].children.len(), 1);
}

#[test]
fn unresolved_media_is_reported_not_dropped() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        r#"<p><img src="https://www.example.org/wp-content/uploads/2020/01/lost.jpg" alt="Lost"></p>"#,
        1,
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!()
    };
    assert_eq!(text(runs), "Lost");
    assert!(codes(&out).contains(&"media_unresolved"));
    assert_eq!(out.uploads.len(), 1);
}

#[test]
fn image_in_a_paragraph_splits_it() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        r#"<!-- wp:paragraph --><p>Before <img class="wp-image-20" src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg"> after</p><!-- /wp:paragraph -->"#,
        1,
    );
    assert_eq!(kinds(&out.tree.blocks), vec!["p", "img", "p"]);
}

#[test]
fn unsafe_links_and_scripts_are_removed_with_a_report() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        r#"<p><a href="javascript:alert(1)">click</a></p><script>alert(2)</script>"#,
        1,
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!()
    };
    assert_eq!(runs[0].href, None);
    assert_eq!(out.tree.blocks.len(), 1);
    let codes = codes(&out);
    assert!(
        codes.contains(&"unsafe_link_dropped") && codes.contains(&"element_dropped"),
        "{codes:?}"
    );
}

#[test]
fn self_referencing_reusable_blocks_show_once() {
    let mut fx = Fixture::new();
    fx.reusable.insert(
        70,
        "<!-- wp:paragraph --><p>Loop</p><!-- /wp:paragraph --><!-- wp:block {\"ref\":70} /-->"
            .to_owned(),
    );
    let out = fx.convert_str("<!-- wp:block {\"ref\":70} /-->", 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["p"]);
    assert!(codes(&out).contains(&"block_unsupported"));

    // Two blocks showing each other many times: each is shown once per path, not
    // multiplied out.
    let many = "<!-- wp:block {\"ref\":72} /-->".repeat(20);
    fx.reusable.insert(
        71,
        format!("<!-- wp:paragraph --><p>A</p><!-- /wp:paragraph -->{many}"),
    );
    let many = "<!-- wp:block {\"ref\":71} /-->".repeat(20);
    fx.reusable.insert(
        72,
        format!("<!-- wp:paragraph --><p>B</p><!-- /wp:paragraph -->{many}"),
    );
    let out = fx.convert_str("<!-- wp:block {\"ref\":71} /-->", 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["p"; 21]);
}

#[test]
fn block_content_in_a_caption_follows_the_image() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        r#"<figure><img class="wp-image-20" src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg"><figcaption>Cap<ul><li>Item</li></ul>tail</figcaption></figure>"#,
        1,
    );
    assert_eq!(
        kinds(&out.tree.blocks),
        vec!["img", "p", "list", "p"],
        "{:#?}",
        out.tree.blocks
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[1].kind else {
        unreachable!()
    };
    assert_eq!(text(runs), "Cap");
}

#[test]
fn a_figure_with_text_besides_its_images_keeps_the_text() {
    let fx = Fixture::new();
    let img = r#"<img class="wp-image-20" src="https://www.example.org/wp-content/uploads/2024/03/cat.jpg">"#;
    let out = fx.convert_str(
        &format!(r#"<figure class="wp-block-table"><table><tr><td>Kept text</td><td>{img}{img}</td></tr></table></figure>"#),
        1,
    );
    let all: String = out
        .tree
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => Some(text(runs)),
            _ => None,
        })
        .collect();
    assert!(all.contains("Kept text"), "{:#?}", out.tree.blocks);
    assert!(codes(&out).contains(&"table_flattened"));

    // Text beside a single image is kept too.
    let out = fx.convert_str(&format!("<figure>{img}<p>Beside</p></figure>"), 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["img", "p"]);
}

#[test]
fn nested_tables_are_not_duplicated() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        "<table><tr><td>outer<table><tr><td>INNER</td></tr></table></td></tr></table>",
        1,
    );
    let all: Vec<String> = out
        .tree
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => Some(text(runs)),
            _ => None,
        })
        .collect();
    assert_eq!(
        all.iter().filter(|t| t.contains("INNER")).count(),
        1,
        "{all:?}"
    );
    assert_eq!(
        codes(&out)
            .iter()
            .filter(|c| **c == "table_flattened")
            .count(),
        2
    );
}

#[test]
fn shortcodes_in_attributes_and_code_stay_as_written() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        r#"<p><img alt="[gallery ids=5]" src="https://other.example.net/z.png"> after</p>"#,
        1,
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!()
    };
    assert_eq!(text(runs), "[gallery ids=5]");
    assert_eq!(
        runs[0].href.as_deref(),
        Some("https://other.example.net/z.png")
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[1].kind else {
        panic!()
    };
    assert_eq!(text(runs), "after");

    let out = fx.convert_str("<pre>a = [foo x=\"1\"];</pre>", 1);
    let BlockKind::Code { source, .. } = &out.tree.blocks[0].kind else {
        panic!()
    };
    assert_eq!(source, "a = [foo x=\"1\"];");
}

#[test]
fn unclosed_brackets_are_linear() {
    let fx = Fixture::new();
    let body = "[aa x=1 ".repeat(100_000) + &"[bb]".repeat(100_000);
    let started = std::time::Instant::now();
    fx.convert_str(&body, 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn containers_flatten_and_keep_their_content() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:group --><div class="wp-block-group"><!-- wp:paragraph --><p>Left</p><!-- /wp:paragraph --><!-- wp:image {"id":21} --><figure class="wp-block-image"><img src="https://www.example.org/wp-content/uploads/2024/03/dog.png" class="wp-image-21"/></figure><!-- /wp:image --></div><!-- /wp:group -->"#;
    let out = fx.convert_str(body, 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["p", "img"]);
    assert!(codes(&out).contains(&"layout_flattened"));
}

#[test]
fn footnotes_become_a_list() {
    let fx = Fixture::new();
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Fake,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 1,
        footnotes: Some(r#"[{"content":"A <em>note</em>.","id":"n1"}]"#),
        styles: &super::NoStyles,
    };
    let out = convert(
        "<!-- wp:paragraph --><p>Text</p><!-- /wp:paragraph --><!-- wp:footnotes /-->",
        &ctx,
    );
    assert_eq!(kinds(&out.tree.blocks), vec!["p", "list"]);
}

#[test]
fn code_shortcodes_and_verse() {
    let fx = Fixture::new();
    let out = fx.convert_str("[code language=\"rust\"]\nfn main() {}\n[/code]", 1);
    let BlockKind::Code { language, source } = &out.tree.blocks[0].kind else {
        panic!()
    };
    assert_eq!(
        (language.as_deref(), source.as_str()),
        (Some("rust"), "fn main() {}")
    );

    let out = fx.convert_str(
        "<!-- wp:verse --><pre class=\"wp-block-verse\">Roses\nare red</pre><!-- /wp:verse -->",
        1,
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!()
    };
    assert_eq!(text(runs), "Roses\nare red");
}

#[test]
fn comments_convert_as_classic_text() {
    let fx = Fixture::new();
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Fake,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 10,
        footnotes: None,
        styles: &super::NoStyles,
    };
    let out = convert_classic(
        "Lovely trip.\n\nTwo paragraphs, <em>with</em> a line\nbreak.",
        &ctx,
    );
    assert_eq!(kinds(&out.tree.blocks), vec!["p", "p"]);
    assert_eq!(plain_text("A <em>night</em>  train."), "A night train.");
}
