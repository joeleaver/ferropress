//! Enlarge on click: a picture that enlarges is a plain link to its own full-size file, with
//! the overlay script after it (or after its gallery, once); a picture with a link of its own,
//! or no real media, stays as it was.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::{RenderMode, render};

const A: &str = "11111111-2222-4333-8444-aaaaaaaaaaaa";
const B: &str = "11111111-2222-4333-8444-bbbbbbbbbbbb";
const SCRIPT: &str = "<script type=\"module\" src=\"/_fp/enlarge.js\"></script>";

fn image(media: &str, alt: &str, href: Option<&str>, enlarge: bool) -> Block {
    Block {
        uid: media.to_owned(),
        kind: BlockKind::Image {
            media: media.to_owned(),
            alt: alt.to_owned(),
            caption: Vec::new(),
            align: None,
            href: href.map(str::to_owned),
            width: None,
            enlarge,
        },
        children: Vec::new(),
        style: None,
    }
}

fn gallery(enlarge: bool, images: Vec<Block>) -> Block {
    Block {
        uid: "g".to_owned(),
        kind: BlockKind::Gallery {
            columns: None,
            enlarge,
        },
        children: images,
        style: None,
    }
}

fn html(blocks: Vec<Block>) -> String {
    render(&BlockTree::from_blocks(blocks), RenderMode::Publish).into_string()
}

#[test]
fn an_image_that_enlarges_links_to_its_full_size_file_then_names_the_script() {
    let mut pic = image(A, "a harbour", None, true);
    if let BlockKind::Image { caption, .. } = &mut pic.kind {
        *caption = vec![InlineRun {
            text: "At dawn".to_owned(),
            marks: Vec::new(),
            href: None,
            new_window: false,
            color: None,
        }];
    }
    assert_eq!(
        html(vec![pic]),
        format!(
            "<figure class=\"fp-image\"><a class=\"fp-enlarge\" href=\"/media/{A}\" data-fp-enlarge>\
             <img data-media-id=\"{A}\" alt=\"a harbour\" loading=\"lazy\"></a>\
             <figcaption>At dawn</figcaption></figure>{SCRIPT}"
        )
    );
}

#[test]
fn a_picture_with_no_alt_text_names_its_link() {
    let out = html(vec![image(A, " ", None, true)]);
    assert!(
        out.contains("data-fp-enlarge aria-label=\"Enlarge image\">"),
        "{out}"
    );
}

#[test]
fn a_link_of_its_own_or_no_real_media_never_enlarges() {
    // Both refused on save; a hand-stored tree renders without the overlay.
    let linked = html(vec![image(A, "x", Some("/about/"), true)]);
    assert!(linked.contains("<a href=\"/about/\"><img"), "{linked}");
    let bogus = html(vec![image("not a token", "x", None, true)]);
    for out in [linked, bogus] {
        assert!(!out.contains("fp-enlarge"), "{out}");
        assert!(!out.contains(SCRIPT), "{out}");
    }
}

#[test]
fn an_image_that_does_not_enlarge_is_unchanged() {
    assert_eq!(
        html(vec![image(A, "x", None, false)]),
        format!(
            "<figure class=\"fp-image\"><img data-media-id=\"{A}\" alt=\"x\" loading=\"lazy\"></figure>"
        )
    );
}

#[test]
fn a_gallery_that_enlarges_does_so_for_each_unlinked_picture_and_names_the_script_once() {
    let out = html(vec![gallery(
        true,
        vec![
            image(A, "one", None, false),
            image(B, "two", Some("https://example.com/"), false),
        ],
    )]);
    assert!(
        out.contains(&format!(
            "<a class=\"fp-enlarge\" href=\"/media/{A}\" data-fp-enlarge>"
        )),
        "{out}"
    );
    assert!(
        out.contains("<a href=\"https://example.com/\"><img"),
        "{out}"
    );
    assert!(!out.contains(&format!("href=\"/media/{B}\"")), "{out}");
    assert_eq!(out.matches(SCRIPT).count(), 1, "{out}");
    assert!(
        out.ends_with(&format!("</figure></figure>{SCRIPT}")),
        "{out}"
    );
}

#[test]
fn one_enlarging_picture_in_a_gallery_names_the_script_after_the_grid() {
    let out = html(vec![gallery(
        false,
        vec![image(A, "one", None, true), image(B, "two", None, false)],
    )]);
    assert_eq!(out.matches("data-fp-enlarge").count(), 1, "{out}");
    assert_eq!(out.matches(SCRIPT).count(), 1, "{out}");
    assert!(
        out.ends_with(&format!("</figure></figure>{SCRIPT}")),
        "{out}"
    );
}

#[test]
fn a_gallery_with_nothing_to_enlarge_names_no_script() {
    let out = html(vec![gallery(
        true,
        vec![image(B, "two", Some("/x/"), false)],
    )]);
    assert!(!out.contains(SCRIPT), "{out}");
}
