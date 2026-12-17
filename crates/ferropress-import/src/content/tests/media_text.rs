//! `core/media-text` → a layout of a media cell and a text cell, on markup as the block
//! editor saves it (`tests/fixtures/folio.wxr`).

use super::*;
use crate::content::version::{LAYOUT_WIDTH_DROPPED, MEDIA_TEXT_FLATTENED, Summary, earlier_codes};

pub(super) const FOLIO: &str = include_str!("../../../tests/fixtures/folio.wxr");

/// The folio's two pictures are imported; its video is not (media holds images only).
pub(super) struct FolioMedia;

impl Resolve for FolioMedia {
    fn media(&self, attachment: u64) -> Option<String> {
        matches!(attachment, 310 | 311).then(|| format!("dddd0{attachment}"))
    }
    fn upload(&self, _: &str) -> Option<String> {
        None
    }
    fn item_path(&self, item: u64) -> Option<String> {
        (item == 302).then(|| "/more-work".to_owned())
    }
}

/// `content` converted as the folio's page `item`.
pub(super) fn folio(content: Option<&str>, item: u64) -> Converted {
    folio_under(content, item, &super::super::NoStyles)
}

/// [`folio`], under a theme that declares `styles`.
pub(super) fn folio_under(
    content: Option<&str>,
    item: u64,
    styles: &dyn super::super::Styles,
) -> Converted {
    let fx = Fixture::from_wxr(FOLIO);
    let body = fx.export.items.iter().find(|i| i.id == item).unwrap();
    let ctx = Context {
        urls: &fx.urls,
        resolve: &FolioMedia,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item,
        footnotes: None,
        styles,
    };
    let out = convert(content.unwrap_or(&body.content), &ctx);
    out.tree.validate().expect("a converted tree is valid");
    out
}

/// A layout's align, stack and width.
fn settings(b: &Block) -> (Option<&str>, Option<&str>, Option<&str>) {
    let BlockKind::Layout {
        align,
        stack,
        width,
        ..
    } = &b.kind
    else {
        panic!("not a layout: {b:#?}")
    };
    (align.as_deref(), stack.as_deref(), width.as_deref())
}

fn sizes(b: &Block) -> Vec<Option<&str>> {
    b.children
        .iter()
        .map(|c| match &c.kind {
            BlockKind::Cell { size, .. } => size.as_deref(),
            other => panic!("not a cell: {other:#?}"),
        })
        .collect()
}

fn messages<'c>(c: &'c Converted, code: &str) -> Vec<&'c str> {
    c.issues
        .iter()
        .filter(|i| i.code == code)
        .map(|i| i.message.as_str())
        .collect()
}

/// A media-text block of `attrs`, as WordPress 6.3 and later save it, with the gate picture and one paragraph.
fn one(attrs: &str) -> String {
    format!(
        "<!-- wp:media-text {attrs} --><div class=\"wp-block-media-text is-stacked-on-mobile\">\
         <figure class=\"wp-block-media-text__media\"><img src=\"https://folio.example.org/wp-content/uploads/2026/11/gate.png\" alt=\"\" class=\"wp-image-311\"/></figure>\
         <div class=\"wp-block-media-text__content\"><!-- wp:paragraph --><p>Text</p><!-- /wp:paragraph --></div></div>\
         <!-- /wp:media-text -->"
    )
}

#[test]
fn a_front_page_of_media_and_text_keeps_its_shares_centring_and_stacking() {
    let out = folio(None, 301);
    assert!(messages(&out, "layout_flattened").is_empty());
    assert!(messages(&out, "layout_setting_dropped").is_empty());
    let [narrow, half] = &out.tree.blocks[..] else {
        panic!("{:#?}", out.tree.blocks)
    };
    // WordPress 6.0 says "wide" in the class alone.
    assert_eq!(settings(narrow), (Some("center"), None, Some("wide")));
    assert_eq!(sizes(narrow), [Some("15%"), None]);
    assert_eq!(kinds(&narrow.children[0].children), ["img"]);
    let BlockKind::Image { media, alt, .. } = &narrow.children[0].children[0].kind else {
        unreachable!()
    };
    assert_eq!(
        (media.as_str(), alt.as_str()),
        ("dddd0310", "A round badge")
    );
    assert_eq!(kinds(&narrow.children[1].children), ["p", "p"]);

    assert_eq!(settings(half), (Some("center"), None, None));
    assert_eq!(sizes(half), [Some("50%"), None]);
    assert_eq!(kinds(&half.children[0].children), ["img"]);
    assert_eq!(kinds(&half.children[1].children), ["h", "p"]);
}

#[test]
fn a_right_hand_picture_comes_second_and_what_a_layout_cannot_say_is_reported() {
    let out = folio(None, 302);
    let [right, video] = &out.tree.blocks[..] else {
        panic!("{:#?}", out.tree.blocks)
    };
    assert_eq!(settings(right), (Some("start"), None, Some("full")));
    assert_eq!(sizes(right), [None, Some("62.5%")]);
    assert_eq!(kinds(&right.children[0].children), ["p"]);
    let BlockKind::Image { href, .. } = &right.children[1].children[0].kind else {
        panic!("{right:#?}")
    };
    assert_eq!(href.as_deref(), Some("/more-work"));
    let dropped = messages(&out, "layout_setting_dropped");
    assert_eq!(dropped.len(), 3, "{dropped:#?}");
    assert!(
        dropped[0].contains("comes after the text"),
        "{}",
        dropped[0]
    );
    assert!(dropped[1].contains("cropped to fill"), "{}", dropped[1]);
    assert!(dropped[2].contains("new window"), "{}", dropped[2]);

    // A video that stays beside its text on every screen, as a link to its file.
    assert_eq!(settings(video), (Some("end"), Some("never"), None));
    assert_eq!(sizes(video), [Some("50%"), None]);
    assert_eq!(kinds(&video.children[0].children), ["p"]);
    let media = messages(&out, "non_image_media");
    assert_eq!(media.len(), 1);
    assert!(
        media[0].ends_with("(in a layout: the media of a media-text block)"),
        "{}",
        media[0]
    );
}

#[test]
fn a_media_width_that_leaves_no_row_for_the_text_is_half_and_reported() {
    for width in ["100", "0", "250", "\"wide\""] {
        let out = folio(Some(&one(&format!("{{\"mediaWidth\":{width}}}"))), 301);
        assert_eq!(sizes(&out.tree.blocks[0]), [Some("50%"), None], "{width}");
        assert_eq!(messages(&out, "layout_setting_dropped").len(), 1, "{width}");
    }
    let out = folio(Some(&one("{\"mediaWidth\":33.333333333}")), 301);
    assert_eq!(sizes(&out.tree.blocks[0]), [Some("33.3333%"), None]);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn an_unsaid_stacking_or_width_is_what_the_saved_classes_say() {
    // WordPress 5.3: wide and unstacked were the defaults, so neither is an attribute; a
    // right-hand picture's figure came first in the markup too.
    let classes = |attrs: &str, classes: &str| {
        one(attrs).replace("wp-block-media-text is-stacked-on-mobile", classes)
    };
    let old = classes(
        "{\"mediaPosition\":\"right\"}",
        "wp-block-media-text alignwide has-media-on-the-right",
    );
    let out = folio(Some(&old), 301);
    let layout = &out.tree.blocks[0];
    assert_eq!(
        settings(layout),
        (Some("center"), Some("never"), Some("wide"))
    );
    assert_eq!(sizes(layout), [None, Some("50%")]);
    assert_eq!(kinds(&layout.children[1].children), ["img"]);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    // What the attributes say wins, a cleared alignment (`""`) included.
    let told = classes(
        "{\"align\":\"\",\"isStackedOnMobile\":true}",
        "wp-block-media-text alignwide",
    );
    let out = folio(Some(&told), 301);
    assert_eq!(settings(&out.tree.blocks[0]), (Some("center"), None, None));
}

/// `body`'s figure with `media` in it instead of its picture.
fn with_media(body: &str, media: &str) -> String {
    let (start, end) = (body.find("<img").unwrap(), body.find("</figure>").unwrap());
    format!("{}{media}{}", &body[..start], &body[end..])
}

#[test]
fn a_featured_image_is_always_reported_and_media_chosen_with_one_is_kept() {
    // The editor can leave the setting on when a picture or video is chosen, and can
    // leave `mediaType` out: WordPress goes by the setting alone.
    for attrs in [
        "{\"useFeaturedImage\":true}",
        "{\"useFeaturedImage\":true,\"mediaType\":\"image\"}",
        "{\"useFeaturedImage\":true,\"mediaId\":7,\"mediaType\":\"image\"}",
    ] {
        let picture = one(attrs);
        let video = with_media(
            &picture,
            "<video src=\"https://media.example/a.mp4\"></video>",
        );
        for (body, media) in [
            (with_media(&picture, ""), &[][..]),
            (picture, &["img"][..]),
            (video, &["p"][..]),
        ] {
            let out = folio(Some(&body), 301);
            let layout = &out.tree.blocks[0];
            assert_eq!(kinds(&layout.children[0].children), media, "{body}");
            assert_eq!(kinds(&layout.children[1].children), ["p"], "{body}");
            let found = messages(&out, "block_unsupported");
            assert_eq!(found.len(), 1, "{body}: {found:?}");
            assert!(
                found[0].contains("the entry's featured image"),
                "{}",
                found[0]
            );
        }
    }
}

#[test]
fn a_featured_image_is_reported_when_the_layout_is_flattened() {
    let mut body = one("{\"useFeaturedImage\":true}");
    for _ in 0..4 {
        body = format!(
            "<!-- wp:columns --><div class=\"wp-block-columns\"><!-- wp:column --><div class=\"wp-block-column\">{body}</div><!-- /wp:column --></div><!-- /wp:columns -->"
        );
    }
    let out = folio(Some(&body), 301);
    assert_eq!(messages(&out, "layout_flattened").len(), 1);
    assert_eq!(messages(&out, "block_unsupported").len(), 1);
}

#[test]
fn chosen_media_its_markup_lacks_is_reported_and_a_media_type_alone_is_not() {
    let empty = |attrs: &str| with_media(&one(attrs), "");
    let out = folio(Some(&empty("{\"mediaId\":7,\"mediaType\":\"image\"}")), 301);
    let found = messages(&out, "block_unsupported");
    assert_eq!(found.len(), 1);
    assert!(
        found[0].contains("holds no picture or video"),
        "{}",
        found[0]
    );
    // What switching the featured image on and off again leaves.
    let out = folio(Some(&empty("{\"mediaType\":\"image\"}")), 301);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn a_block_with_no_media_yet_keeps_its_text_beside_an_empty_cell() {
    let body = "<!-- wp:media-text --><div class=\"wp-block-media-text\">\
        <figure class=\"wp-block-media-text__media\"></figure>\
        <div class=\"wp-block-media-text__content\"><!-- wp:paragraph --><p>Text</p><!-- /wp:paragraph --></div></div>\
        <!-- /wp:media-text -->";
    let out = folio(Some(body), 301);
    let layout = &out.tree.blocks[0];
    assert!(layout.children[0].children.is_empty());
    assert_eq!(kinds(&layout.children[1].children), ["p"]);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn inside_columns_it_keeps_no_width_and_too_deep_it_flattens() {
    let mut body = one("{\"align\":\"wide\"}");
    for depth in 1..=4 {
        body = format!(
            "<!-- wp:columns {{\"align\":\"full\"}} --><div class=\"wp-block-columns\"><!-- wp:column --><div class=\"wp-block-column\">{body}</div><!-- /wp:column --></div><!-- /wp:columns -->"
        );
        let out = folio(Some(&body), 301);
        let outer = &out.tree.blocks[0];
        // Columns keep their width too; what is inside them has the column's.
        assert_eq!(settings(outer).2, Some("full"));
        let mut inner = &outer.children[0].children;
        for _ in 1..depth {
            assert_eq!(settings(&inner[0]).2, None);
            inner = &inner[0].children[0].children;
        }
        if depth < 4 {
            assert_eq!(kinds(inner), ["layout"], "{depth}");
            assert_eq!(settings(&inner[0]), (Some("center"), None, None));
            assert!(messages(&out, "layout_flattened").is_empty());
        } else {
            assert_eq!(kinds(inner), ["img", "p"]);
            assert_eq!(messages(&out, "layout_flattened").len(), 1);
        }
    }
}

#[test]
fn a_converter_before_10_flattened_it_and_dropped_a_layouts_width() {
    let now = Summary::of(&folio(None, 301));
    let half = Summary::of(&folio(Some(&one("{}")), 301));
    for version in 0..10 {
        let then = earlier_codes(version, &now, None);
        assert!(then.contains(MEDIA_TEXT_FLATTENED), "{version}");
        assert!(then.contains(LAYOUT_WIDTH_DROPPED), "{version}");
        assert!(!earlier_codes(version, &half, None).contains(LAYOUT_WIDTH_DROPPED));
    }
    assert_eq!(earlier_codes(10, &now, None), now.codes);
    let wide = "<!-- wp:columns {\"align\":\"wide\"} --><div class=\"wp-block-columns\"><!-- wp:column --><div class=\"wp-block-column\"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --></div><!-- /wp:column --></div><!-- /wp:columns -->";
    let columns = Summary::of(&folio(Some(wide), 301));
    let then = earlier_codes(9, &columns, None);
    assert!(then.contains(LAYOUT_WIDTH_DROPPED) && !then.contains(MEDIA_TEXT_FLATTENED));
}
