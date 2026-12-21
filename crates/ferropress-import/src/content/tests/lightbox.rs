//! The Lightbox Block plugin's gallery (`lbb/lightbox`): a gallery of its pictures from
//! the block's attributes; what it can't hold reported; the thumbnail never read.

use super::*;
use crate::content::lightbox::{LIGHTBOX_ITEM_DROPPED, LIGHTBOX_LAYOUT_DROPPED};
use crate::content::version::{ENLARGE_DROPPED, LIGHTBOX_LOST, Summary, earlier_codes};

const UPLOADS: &str = "https://www.example.org/wp-content/uploads";
/// The plugin's own demo picture, which an old block saved as each thumbnail.
const DEMO: &str = "https://bblockswp.com/wp-content/demo/img/green-hill.jpg";

/// A self-closing `lbb/lightbox` block with these attributes.
fn lightbox(attrs: serde_json::Value) -> String {
    format!("<!-- wp:lbb/lightbox {attrs} /-->")
}

/// An image item showing `content`, its thumbnail the demo picture.
fn item(content: &str, caption: &str) -> serde_json::Value {
    serde_json::json!({"type": "image", "thumbnail": DEMO, "content": content, "caption": caption})
}

/// Each image of a gallery: its media token, alt, caption text and link.
fn pictures(gallery: &Block) -> Vec<(String, String, String, Option<String>)> {
    gallery
        .children
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Image {
                media,
                alt,
                caption,
                href,
                ..
            } => (media.clone(), alt.clone(), text(caption), href.clone()),
            other => panic!("not an image: {other:?}"),
        })
        .collect()
}

#[test]
fn a_gallery_shows_its_pictures_three_to_a_row_with_captions_enlarging_on_click() {
    let fx = Fixture::new();
    let body = lightbox(serde_json::json!({
        "cId": "abc", "lightboxType": "gallery",
        "items": [
            item(&format!("{UPLOADS}/2024/03/cat-scaled.jpg"), "On the <strong>night</strong> train"),
            item(&format!("{UPLOADS}/2024/03/dog.png"), ""),
        ],
    }));
    let out = fx.convert_str(&body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    assert_eq!(kinds(&out.tree.blocks), ["gallery"]);
    let gallery = &out.tree.blocks[0];
    assert!(matches!(
        gallery.kind,
        BlockKind::Gallery {
            columns: Some(3),
            enlarge: true
        }
    ));
    let pics = pictures(gallery);
    assert_eq!(pics.len(), 2);
    assert_eq!(pics[0].0, "aaaa0020");
    assert_eq!(pics[0].1, "A cat on a seat", "the attachment's alt text");
    assert_eq!(pics[0].2, "On the night train", "the caption, read as HTML");
    assert_eq!(pics[1].0, "aaaa0021");
    assert_eq!(pics[1].2, "");
    // The gallery enlarges on click in their place: no image links or enlarges itself.
    for (_, _, _, href) in &pics {
        assert_eq!(href.as_deref(), None);
    }
    assert!(
        gallery
            .children
            .iter()
            .all(|b| matches!(b.kind, BlockKind::Image { enlarge: false, .. }))
    );
    // The thumbnail is never read: nothing to fetch from the plugin's host.
    assert!(out.external_images.is_empty(), "{:?}", out.external_images);
    let json = serde_json::to_string(&out.tree).unwrap();
    assert!(!json.contains("bblockswp"), "{json}");
}

#[test]
fn the_desktop_column_count_is_kept() {
    let fx = Fixture::new();
    let pic = item(&format!("{UPLOADS}/2024/03/dog.png"), "");
    for (columns, want) in [
        (
            serde_json::json!({"desktop": 4, "tablet": 2, "mobile": 1}),
            4,
        ),
        (serde_json::json!(2), 2),
        (serde_json::json!({"desktop": 0}), 3),
        (serde_json::json!({"desktop": 12}), 8),
    ] {
        let body = lightbox(serde_json::json!({
            "lightboxType": "gallery", "columns": columns, "items": [pic.clone()],
        }));
        let out = fx.convert_str(&body, 1);
        assert!(
            matches!(out.tree.blocks[0].kind, BlockKind::Gallery { columns: Some(c), .. } if c == want),
            "{columns}: {:?}",
            out.tree.blocks[0].kind
        );
    }
}

#[test]
fn a_picture_that_is_not_an_imported_attachment_is_reported_and_linked() {
    let fx = Fixture::new();
    let missing = format!("{UPLOADS}/2023/11/picture-01.jpg");
    let body = lightbox(serde_json::json!({
        "lightboxType": "gallery",
        "items": [
            item(&format!("{UPLOADS}/2024/03/dog.png"), ""),
            item(&missing, "Gone"),
            item("https://elsewhere.example.net/far.jpg", ""),
        ],
    }));
    let out = fx.convert_str(&body, 1);
    // Each picture that isn't kept is reported once: it has no link of its own to report.
    assert_eq!(
        codes(&out),
        ["media_unresolved", "external_image"],
        "{:#?}",
        out.issues
    );
    assert!(
        out.issues
            .iter()
            .any(|i| i.detail.as_deref() == Some(missing.as_str())),
        "{:#?}",
        out.issues
    );
    // The imported one stays in the gallery; the others follow it as links, with
    // their captions.
    assert_eq!(kinds(&out.tree.blocks), ["gallery", "p", "p", "p"]);
    assert_eq!(pictures(&out.tree.blocks[0]).len(), 1);
    // The other site's picture is what an import that fetches images fetches; the
    // thumbnail never is.
    assert_eq!(
        out.external_images,
        ["https://elsewhere.example.net/far.jpg"]
    );
}

#[test]
fn items_that_are_not_pictures_are_reported() {
    let fx = Fixture::new();
    let body = lightbox(serde_json::json!({
        "lightboxType": "gallery", "layout": "masonry",
        "items": [
            {"type": "video", "thumbnail": DEMO, "content": "https://www.youtube.com/watch?v=abc"},
            {"type": "image", "thumbnail": DEMO, "content": "  "},
            {"thumbnail": DEMO, "content": format!("{UPLOADS}/2024/03/cat-scaled.jpg")},
            item(&format!("{UPLOADS}/2024/03/dog.png"), ""),
        ],
    }));
    let out = fx.convert_str(&body, 1);
    let dropped: Vec<_> = out
        .issues
        .iter()
        .filter(|i| i.code == LIGHTBOX_ITEM_DROPPED)
        .collect();
    assert_eq!(dropped.len(), 3, "{:#?}", out.issues);
    assert!(
        dropped[0].message.contains("item 1"),
        "{}",
        dropped[0].message
    );
    assert!(
        dropped[0].message.contains("`video`"),
        "{}",
        dropped[0].message
    );
    assert!(
        dropped[1].message.contains("item 2"),
        "{}",
        dropped[1].message
    );
    assert!(
        dropped[2].message.contains("no type"),
        "{}",
        dropped[2].message
    );
    assert!(codes(&out).contains(&LIGHTBOX_LAYOUT_DROPPED));
    assert_eq!(pictures(&out.tree.blocks[0]).len(), 1);
}

#[test]
fn other_lightboxes_and_empty_galleries_are_reported_not_imported() {
    let fx = Fixture::new();
    for attrs in [
        serde_json::json!({"lightboxType": "button", "items": [item(&format!("{UPLOADS}/2024/03/dog.png"), "")]}),
        serde_json::json!({"items": []}),
        serde_json::json!({"lightboxType": "gallery", "items": []}),
        serde_json::json!({"lightboxType": "gallery"}),
        serde_json::json!({"lightboxType": "gallery", "layout": "masonry",
            "items": [{"type": "video", "content": "https://www.youtube.com/watch?v=abc"}]}),
    ] {
        let out = fx.convert_str(&lightbox(attrs.clone()), 1);
        assert!(out.tree.blocks.is_empty(), "{attrs}");
        let kept: Vec<_> = codes(&out)
            .into_iter()
            .filter(|c| *c != LIGHTBOX_ITEM_DROPPED)
            .collect();
        assert_eq!(kept, ["block_unsupported"], "{attrs}");
        let unsupported = out
            .issues
            .iter()
            .find(|i| i.code == "block_unsupported")
            .unwrap();
        assert!(
            unsupported.message.contains("lbb/lightbox"),
            "{}",
            unsupported.message
        );
        // Left out as converter 16 left it: a re-run has nothing to convert again for.
        let now = Summary::of(&out);
        assert!(!now.holds_lightbox, "{attrs}");
        assert_eq!(earlier_codes(16, &now, None), now.codes, "{attrs}");
    }
}

#[test]
fn a_caption_with_blocks_in_it_follows_the_gallery() {
    let fx = Fixture::new();
    let body = lightbox(serde_json::json!({
        "lightboxType": "gallery",
        "items": [item(&format!("{UPLOADS}/2024/03/dog.png"), "Dog<ul><li>good</li></ul>")],
    }));
    let out = fx.convert_str(&body, 1);
    // As in any caption: the words and the list follow, in order.
    assert_eq!(kinds(&out.tree.blocks), ["gallery", "p", "list"]);
    assert!(codes(&out).contains(&"layout_flattened"));
    assert_eq!(pictures(&out.tree.blocks[0]).len(), 1);
}

#[test]
fn a_quote_in_a_picture_address_stays_in_the_address() {
    let fx = Fixture::new();
    let body = lightbox(serde_json::json!({
        "lightboxType": "gallery",
        "items": [item("https://elsewhere.example.net/a\"><script>x</script>.jpg", "")],
    }));
    let out = fx.convert_str(&body, 1);
    assert!(
        !codes(&out).contains(&"element_dropped"),
        "{:#?}",
        out.issues
    );
    assert_eq!(out.external_images.len(), 1, "{:?}", out.external_images);
    assert!(out.external_images[0].contains("script"));
}

#[test]
fn a_converter_before_17_left_the_gallery_out() {
    let fx = Fixture::new();
    let body = lightbox(serde_json::json!({
        "lightboxType": "gallery",
        "items": [item(&format!("{UPLOADS}/2024/03/dog.png"), "")],
    }));
    let now = Summary::of(&fx.convert_str(&body, 1));
    assert!(now.holds_lightbox);
    assert!(earlier_codes(16, &now, None).contains(LIGHTBOX_LOST));
    // Converter 17 linked its pictures to their files: 18 makes the gallery enlarge.
    let at_17 = earlier_codes(17, &now, None);
    assert!(!at_17.contains(LIGHTBOX_LOST) && at_17.contains(ENLARGE_DROPPED));
    assert_eq!(earlier_codes(18, &now, None), now.codes);
    // Another kind of lightbox is left out as before: nothing to convert again for.
    let button = lightbox(serde_json::json!({"lightboxType": "button"}));
    let other = Summary::of(&fx.convert_str(&button, 1));
    assert!(!other.holds_lightbox);
    assert_eq!(earlier_codes(16, &other, None), other.codes);
}
