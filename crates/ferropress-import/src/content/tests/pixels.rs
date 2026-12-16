//! Tracking pixels: external images declared 1×1 or 0×0 are removed.

use super::*;
use crate::content::version::{Summary, superseded};

fn all_text(out: &Converted) -> Vec<String> {
    out.tree
        .blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => text(runs),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn a_pixel_inside_a_sentence_leaves_one_paragraph() {
    let body = "<p>Get it <a href=\"https://shop.example.net/b\">here</a>\
        <img src=\"//ir-na.amazon-adsystem.com/e/ir?t=x-20&amp;o=1\" width=\"1\" height=\"1\" border=\"0\" alt=\"\" style=\"border:none !important\"> today.</p>";
    let out = Fixture::new().convert_str(body, 1);
    assert_eq!(all_text(&out), vec!["Get it here today.".to_owned()]);
    let found: Vec<_> = out
        .issues
        .iter()
        .filter(|i| i.code == "tracking_pixel_dropped")
        .collect();
    assert_eq!(found.len(), 1, "{:?}", out.issues);
    assert_eq!(
        found[0].detail.as_deref(),
        Some("//ir-na.amazon-adsystem.com/e/ir?t=x-20&o=1")
    );
    assert!(!codes(&out).contains(&"external_image"));
}

#[test]
fn a_pixel_alone_leaves_nothing() {
    for body in [
        "<p><img src=\"https://ads.example.net/p.gif\" width=\"1\" height=\"1\"></p>",
        "<p><img src=\"https://ads.example.net/p.gif\" width=\"0\" height=\"0\" /></p>",
        "<p><a href=\"https://ads.example.net/c\"><img src=\"https://ads.example.net/p.gif\" width=\"1px\" height=\"1\"></a></p>",
        "<!-- wp:image --><figure class=\"wp-block-image\"><img src=\"https://ads.example.net/p.gif\" width=\"1\" height=\"1\"/></figure><!-- /wp:image -->",
        "<img src=\"https://ads.example.net/p.gif\" width=\"1\" height=\"1\">",
    ] {
        let out = Fixture::new().convert_str(body, 1);
        assert!(out.tree.blocks.is_empty(), "{body}: {:?}", out.tree.blocks);
        assert_eq!(codes(&out), vec!["tracking_pixel_dropped"], "{body}");
    }
}

#[test]
fn other_images_are_unchanged() {
    for body in [
        // Another size, one side only, or no size at all.
        "<p><img src=\"https://cdn.example.net/a.jpg\" width=\"2\" height=\"1\"></p>",
        "<p><img src=\"https://cdn.example.net/a.jpg\" width=\"1\"></p>",
        "<p><img src=\"https://cdn.example.net/a.jpg\"></p>",
        "<p><img src=\"https://cdn.example.net/a.jpg\" width=\"auto\" height=\"1\"></p>",
        "<p><img src=\"https://cdn.example.net/a.jpg\" width=\"1\" height=\"0\"></p>",
    ] {
        let out = Fixture::new().convert_str(body, 1);
        assert_eq!(codes(&out), vec!["external_image"], "{body}");
    }
    // One naming an attachment is that attachment's image.
    let out = Fixture::new().convert_str(
        "<p><img class=\"wp-image-20\" src=\"https://cdn.example.net/a.jpg\" width=\"1\" height=\"1\"></p>",
        1,
    );
    assert_eq!(kinds(&out.tree.blocks), vec!["img"]);
    // A 1×1 image on the old site itself is not another site's pixel.
    let out = Fixture::new().convert_str(
        "<p><img src=\"https://www.example.org/wp-content/uploads/2024/01/dot.gif\" width=\"1\" height=\"1\"></p>",
        1,
    );
    assert!(
        !codes(&out).contains(&"tracking_pixel_dropped"),
        "{:?}",
        codes(&out)
    );
}

#[test]
fn converters_before_4_reported_a_pixel_as_an_external_image() {
    let out = Fixture::new().convert_str(
        "<p>x<img src=\"https://ads.example.net/p.gif\" width=\"1\" height=\"1\"></p>",
        1,
    );
    let now = Summary::of(&out);
    assert_eq!(
        superseded(3, &now).into_iter().collect::<Vec<_>>(),
        vec!["external_image (for a tracking pixel)"]
    );
    assert!(superseded(4, &now).is_empty());
    let plain = Summary::of(&Fixture::new().convert_str("<p>x</p>", 1));
    assert!(superseded(3, &plain).is_empty());
}
