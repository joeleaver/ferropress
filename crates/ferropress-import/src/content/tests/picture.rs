//! Which picture an image shows when its caption or block names another attachment
//! (`content::picture`): the image's own, reported, wherever such a record sits.

use super::*;
use crate::content::version::{IMAGE_ID_OVERRIDDEN, Summary, earlier_codes};
use crate::report::IMAGE_ID_MISMATCH;

const UPLOADS: &str = "https://www.example.org/wp-content/uploads/2024/03";

/// The media items of every image in `blocks`, inside layouts and galleries too.
fn pictures(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for b in blocks {
        if let BlockKind::Image { media, .. } = &b.kind {
            out.push(media.clone());
        }
        out.extend(pictures(&b.children));
    }
    out
}

/// `body` converted: the pictures it shows, and whether it reported a disagreement
/// (whose message must name both ids) and marked the body for a re-run.
fn shown(body: &str) -> (Vec<String>, bool, bool) {
    let out = Fixture::new().convert_str(body, 1);
    let mismatches: Vec<_> = out
        .issues
        .iter()
        .filter(|i| i.code == IMAGE_ID_MISMATCH)
        .collect();
    assert!(mismatches.len() <= 1, "{:?}", out.issues);
    for m in &mismatches {
        assert!(
            m.message.contains("attachment 20") && m.message.contains("attachment 21"),
            "{}",
            m.message
        );
    }
    let now = Summary::of(&out);
    assert_eq!(
        earlier_codes(12, &now, None).contains(IMAGE_ID_OVERRIDDEN),
        out.image_repicked
    );
    assert!(!earlier_codes(13, &now, None).contains(IMAGE_ID_OVERRIDDEN));
    (
        pictures(&out.tree.blocks),
        !mismatches.is_empty(),
        out.image_repicked,
    )
}

fn dog() -> Vec<String> {
    vec!["aaaa0021".to_owned()]
}

#[test]
fn a_caption_whose_id_names_another_attachment_shows_the_image_and_says_so() {
    // The issue's caption: the picture was replaced, the caption kept the old id.
    let body = format!(
        "[caption id=\"attachment_20\" align=\"alignright\" width=\"200\"]<img class=\"alignleft \
         size-medium wp-image-21\" src=\"{UPLOADS}/dog-300x200.png\"> A caption[/caption]"
    );
    assert_eq!(shown(&body), (dog(), true, true));
}

#[test]
fn an_image_with_no_class_is_the_attachment_its_src_is_a_size_of() {
    let body = format!(
        "[caption id=\"attachment_20\"]<img src=\"{UPLOADS}/dog-300x200.png\"> A caption[/caption]"
    );
    assert_eq!(shown(&body), (dog(), true, true));
    // The original file names it as well as a size does.
    let body = format!("[caption id=\"attachment_20\"]<img src=\"{UPLOADS}/dog.png\"> A[/caption]");
    assert_eq!(shown(&body), (dog(), true, true));
}

#[test]
fn a_caption_that_agrees_with_its_image_is_not_reported() {
    let body = format!(
        "[caption id=\"attachment_21\" width=\"300\"]<img class=\"wp-image-21\" \
         src=\"{UPLOADS}/dog-300x200.png\"> A caption[/caption]"
    );
    assert_eq!(shown(&body), (dog(), false, false));
}

#[test]
fn the_caption_id_is_used_when_the_image_names_nothing() {
    // No class, and no `src` on the old site: only the caption says what it is.
    let body = "[caption id=\"attachment_21\"]<img alt=\"A dog\"> A caption[/caption]";
    assert_eq!(shown(body), (dog(), false, false));
}

#[test]
fn an_image_naming_an_attachment_not_imported_never_shows_the_captions() {
    // The image is attachment 99, which the import does not hold: it becomes a link to
    // where it was, not the caption's (wrong) picture.
    let body = format!(
        "[caption id=\"attachment_20\"]<img class=\"wp-image-99\" src=\"{UPLOADS}/gone.jpg\"> \
         A caption[/caption]"
    );
    let out = Fixture::new().convert_str(&body, 1);
    assert!(pictures(&out.tree.blocks).is_empty());
    let found = codes(&out);
    assert!(found.contains(&IMAGE_ID_MISMATCH), "{found:?}");
    assert!(found.contains(&"media_unresolved"), "{found:?}");
    let m = out
        .issues
        .iter()
        .find(|i| i.code == IMAGE_ID_MISMATCH)
        .unwrap();
    assert!(m.message.contains("attachment 20") && m.message.contains("attachment 99"));
    // Converter 12 showed attachment 20 here.
    assert!(out.image_repicked);
}

#[test]
fn an_image_blocks_id_against_its_class() {
    let img = |id: u64, class: u64| {
        format!(
            "<!-- wp:image {{\"id\":{id}}} --><figure class=\"wp-block-image\"><img \
             src=\"{UPLOADS}/dog.png\" class=\"wp-image-{class}\"/></figure><!-- /wp:image -->"
        )
    };
    assert_eq!(shown(&img(20, 21)), (dog(), true, true));
    assert_eq!(shown(&img(21, 21)), (dog(), false, false));
}

#[test]
fn a_gallerys_images_against_their_ids() {
    // Since WordPress 5.9: a gallery of image blocks.
    let inner = |id: u64| {
        format!(
            "<!-- wp:gallery --><figure class=\"wp-block-gallery\"><!-- wp:image {{\"id\":{id}}} \
             --><figure class=\"wp-block-image\"><img src=\"{UPLOADS}/dog.png\" \
             class=\"wp-image-21\"/></figure><!-- /wp:image --></figure><!-- /wp:gallery -->"
        )
    };
    assert_eq!(shown(&inner(20)), (dog(), true, true));
    assert_eq!(shown(&inner(21)), (dog(), false, false));
    // Before 5.9: one block, each image carrying the gallery's `data-id`.
    let old = |id: u64| {
        format!(
            "<!-- wp:gallery {{\"ids\":[{id}]}} --><figure class=\"wp-block-gallery\"><ul \
             class=\"blocks-gallery-grid\"><li class=\"blocks-gallery-item\"><figure><img \
             src=\"{UPLOADS}/dog.png\" data-id=\"{id}\" class=\"wp-image-21\"/></figure></li>\
             </ul></figure><!-- /wp:gallery -->"
        )
    };
    // Converter 12 put the class ahead of a `data-id` too: same picture, no re-run.
    assert_eq!(shown(&old(20)), (dog(), true, false));
    assert_eq!(shown(&old(21)), (dog(), false, false));
    // A classic gallery's HTML: the `data-id` with no class, against the `src`.
    let classic = format!(
        "<div class=\"gallery\"><figure class=\"gallery-item\"><img src=\"{UPLOADS}/dog-300x200.png\" \
         data-id=\"20\"></figure></div>"
    );
    assert_eq!(shown(&classic), (dog(), true, true));
}

#[test]
fn a_media_text_blocks_media_id_against_its_image() {
    let block = |id: u64| {
        format!(
            "<!-- wp:media-text {{\"mediaId\":{id},\"mediaType\":\"image\"}} --><div \
             class=\"wp-block-media-text\"><figure class=\"wp-block-media-text__media\"><img \
             src=\"{UPLOADS}/dog.png\" class=\"wp-image-21 size-full\"/></figure><div \
             class=\"wp-block-media-text__content\"><!-- wp:paragraph --><p>Hi</p><!-- \
             /wp:paragraph --></div></div><!-- /wp:media-text -->"
        )
    };
    assert_eq!(shown(&block(20)), (dog(), true, true));
    assert_eq!(shown(&block(21)), (dog(), false, false));
}

#[test]
fn an_uploads_file_no_attachment_claims_is_the_images_own_too() {
    // The `src` is a file of the old site's uploads that no attachment of the export
    // claims: that file is the picture (here not imported: a link to where it was), never
    // the caption's attachment, and the two are named in the report.
    let body = format!(
        "[caption id=\"attachment_20\"]<img src=\"{UPLOADS}/stray.jpg\"> A caption[/caption]"
    );
    let out = Fixture::new().convert_str(&body, 1);
    assert!(pictures(&out.tree.blocks).is_empty());
    let m = out
        .issues
        .iter()
        .find(|i| i.code == IMAGE_ID_MISMATCH)
        .expect("reported");
    assert!(
        m.message.contains("attachment 20") && m.message.contains("2024/03/stray.jpg"),
        "{}",
        m.message
    );
    assert!(codes(&out).contains(&"media_unresolved"));
    assert!(out.image_repicked);
}
