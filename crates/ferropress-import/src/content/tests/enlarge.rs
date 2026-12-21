//! WordPress's "enlarge on click" (6.4+): an image block's `"lightbox":{"enabled":true}` and a
//! gallery's `"linkTo":"lightbox"` become `enlarge`, as WordPress shows them: a picture that
//! links somewhere keeps its link and doesn't enlarge.

use super::*;
use crate::content::version::{ENLARGE_DROPPED, Summary, earlier_codes};

const UPLOADS: &str = "https://www.example.org/wp-content/uploads/2024/03";

fn image(attrs: &str, linked: bool) -> String {
    let img = format!("<img src=\"{UPLOADS}/dog.png\" class=\"wp-image-21\"/>");
    let img = if linked {
        format!("<a href=\"{UPLOADS}/dog.png\">{img}</a>")
    } else {
        img
    };
    format!(
        "<!-- wp:image {{\"id\":21{attrs}}} --><figure class=\"wp-block-image\">{img}</figure>\
         <!-- /wp:image -->"
    )
}

fn gallery(attrs: &str, images: &[String]) -> String {
    format!(
        "<!-- wp:gallery {{\"linkTo\":\"none\"{attrs}}} --><figure class=\"wp-block-gallery \
         has-nested-images columns-default\">{}</figure><!-- /wp:gallery -->",
        images.concat()
    )
}

const ON: &str = ",\"lightbox\":{\"enabled\":true}";
const OFF: &str = ",\"lightbox\":{\"enabled\":false}";

/// `(enlarge, href)` of an image block.
fn image_of(b: &Block) -> (bool, Option<&str>) {
    let BlockKind::Image { enlarge, href, .. } = &b.kind else {
        panic!("not an image: {b:#?}")
    };
    (*enlarge, href.as_deref())
}

fn gallery_enlarges(b: &Block) -> bool {
    let BlockKind::Gallery { enlarge, .. } = b.kind else {
        panic!("not a gallery: {b:#?}")
    };
    enlarge
}

fn convert(body: &str) -> Converted {
    let out = Fixture::new().convert_str(body, 1);
    out.tree.validate().expect("a valid tree");
    out
}

#[test]
fn an_image_block_that_enlarges_enlarges() {
    let out = convert(&image(ON, false));
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    assert_eq!(image_of(&out.tree.blocks[0]), (true, None));
    for attrs in [OFF, ""] {
        let out = convert(&image(attrs, false));
        assert_eq!(image_of(&out.tree.blocks[0]), (false, None), "{attrs}");
    }
}

#[test]
fn a_linked_image_keeps_its_link_and_does_not_enlarge() {
    let out = convert(&image(ON, true));
    let (enlarge, href) = image_of(&out.tree.blocks[0]);
    assert!(!enlarge);
    assert!(href.is_some_and(|h| h.starts_with("/media/")), "{href:?}");
}

#[test]
fn a_gallery_set_to_enlarge_enlarges_and_its_images_leave_it_to_it() {
    // What WordPress saves for "Link to: Enlarge on click".
    let body = gallery(
        ",\"linkTo\":\"lightbox\"",
        &[image(ON, false), image(ON, false)],
    )
    .replacen("\"linkTo\":\"none\",", "", 1);
    let out = convert(&body);
    let g = &out.tree.blocks[0];
    assert!(gallery_enlarges(g), "{g:#?}");
    assert_eq!(g.children.len(), 2);
    for image in &g.children {
        assert_eq!(image_of(image), (false, None));
    }
}

#[test]
fn a_gallery_whose_every_image_enlarges_enlarges() {
    // A site with lightbox on for images in its global styles leaves `lightbox` out of each
    // image; only the gallery's `linkTo` says so then. Here each image says so instead.
    let out = convert(&gallery("", &[image(ON, false), image(ON, false)]));
    assert!(gallery_enlarges(&out.tree.blocks[0]));
}

#[test]
fn a_gallery_with_some_enlarging_images_keeps_the_setting_on_those() {
    let out = convert(&gallery("", &[image(ON, false), image("", false)]));
    let g = &out.tree.blocks[0];
    assert!(!gallery_enlarges(g));
    assert_eq!(image_of(&g.children[0]), (true, None));
    assert_eq!(image_of(&g.children[1]), (false, None));
}

#[test]
fn a_rerun_converts_an_entry_that_enlarges_again() {
    for body in [
        image(ON, false),
        gallery(",\"linkTo\":\"lightbox\"", &[image("", false)]),
    ] {
        let now = Summary::of(&convert(&body));
        assert!(now.holds_enlarge, "{body}");
        for version in [0, 16, 17] {
            assert!(earlier_codes(version, &now, None).contains(ENLARGE_DROPPED));
        }
        assert_eq!(earlier_codes(18, &now, None), now.codes);
    }
    let plain = Summary::of(&convert(&image("", false)));
    assert!(!plain.holds_enlarge);
    assert!(!earlier_codes(16, &plain, None).contains(ENLARGE_DROPPED));
}
