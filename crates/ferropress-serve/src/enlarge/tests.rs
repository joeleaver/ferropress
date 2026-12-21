//! The overlay script and the markup it decorates stay in step: the renderer's link is what
//! the script looks for, and every class the script gives themes to style is documented.

use ferropress_core::{Block, BlockKind, BlockTree};
use ferropress_render::{RenderMode, render};

use super::ENLARGE_SCRIPT;

const MEDIA: &str = "11111111-2222-4333-8444-aaaaaaaaaaaa";

/// The theme author's reference, where the overlay's classes are documented.
const THEMES_DOC: &str = include_str!("../../../../docs/themes.md");

fn enlarging_image() -> BlockTree {
    let mut kind = BlockKind::image(MEDIA, "");
    if let BlockKind::Image { enlarge, .. } = &mut kind {
        *enlarge = true;
    }
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000IMGE".to_owned(),
        kind,
        children: Vec::new(),
        style: None,
    }])
}

#[test]
fn the_script_finds_the_link_the_renderer_bakes() {
    let html = render(&enlarging_image(), RenderMode::Publish).into_string();
    assert!(
        html.contains(&format!(
            "<a class=\"fp-enlarge\" href=\"/media/{MEDIA}\" data-fp-enlarge aria-label=\"Enlarge image\">"
        )),
        "{html}"
    );
    assert!(
        ENLARGE_SCRIPT.contains(r#"const LINK = "a.fp-enlarge[data-fp-enlarge][href]";"#),
        "the script's selector no longer matches the baked link"
    );
    // A gallery is how the script groups pictures for next and previous.
    assert!(html.contains("class=\"fp-image\""));
    assert!(ENLARGE_SCRIPT.contains(r#"link.closest(".fp-gallery")"#));
}

#[test]
fn every_class_the_overlay_draws_is_documented_for_themes() {
    let mut classes: Vec<&str> = ENLARGE_SCRIPT
        .match_indices("fp-lightbox")
        .map(|(at, _)| {
            let rest = &ENLARGE_SCRIPT[at..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(rest.len());
            &rest[..end]
        })
        // `fp-lightbox-in` is the fade's keyframes, `fp-lightbox-caption` an id.
        .filter(|c| *c != "fp-lightbox-in" && *c != "fp-lightbox-caption")
        .collect();
    classes.sort_unstable();
    classes.dedup();
    assert!(classes.len() >= 8, "{classes:?}");
    for class in classes {
        assert!(
            THEMES_DOC.contains(&format!("`{class}`")) || THEMES_DOC.contains(&format!(".{class}")),
            "docs/themes.md doesn't document {class}"
        );
    }
}
