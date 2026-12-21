//! The edits a figure card makes, on the block itself: each takes the figure as it
//! is held and returns the edited copy (or why the author's input can't be kept),
//! which the card then holds under a new key. Plain functions, so they are tested
//! without a browser.

use ferropress_core::block::{Block, BlockKind};
use ferropress_core::{GALLERY_COLUMNS_RANGE, IMAGE_WIDTH_RANGE};
use ferropress_editor_bridge::figure_edit::recaption;

/// The alignment buttons: label and the block's `align` value (`None` is the
/// theme's default placement).
pub(super) const ALIGNMENTS: [(&str, Option<&str>); 6] = [
    ("None", None),
    ("Left", Some("left")),
    ("Center", Some("center")),
    ("Right", Some("right")),
    ("Wide", Some("wide")),
    ("Full", Some("full")),
];

/// An image's fields as the card shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ImageView {
    pub media: String,
    pub alt: String,
    pub caption: String,
    pub align: Option<String>,
    pub href: String,
    pub width: String,
    pub enlarge: bool,
}

/// `block`'s image fields, or `None` when it isn't an image.
pub(super) fn image_view(block: &Block) -> Option<ImageView> {
    let BlockKind::Image {
        media,
        alt,
        caption,
        align,
        href,
        width,
        enlarge,
    } = &block.kind
    else {
        return None;
    };
    Some(ImageView {
        media: media.clone(),
        alt: alt.clone(),
        caption: ferropress_editor_bridge::figure_edit::caption_text(caption),
        align: align.clone(),
        href: href.clone().unwrap_or_default(),
        width: width.map(|w| w.to_string()).unwrap_or_default(),
        enlarge: *enlarge,
    })
}

/// One field of an image, as the author typed or chose it.
#[derive(Clone, Debug)]
pub(super) enum ImageEdit {
    Alt(String),
    Caption(String),
    Align(Option<&'static str>),
    Href(String),
    Width(String),
    /// Whether clicking the picture opens it full size in an overlay.
    Enlarge(bool),
    /// Another picture from the library: its media URL and alt text. The alt text
    /// is kept when the new one has none.
    Media {
        url: String,
        alt: String,
    },
}

/// Why a picture can't both enlarge and link somewhere: enlarging opens the picture
/// itself, full size, so there is no other place for it to go.
const ENLARGE_OR_LINK: &str = "A picture that enlarges on click opens itself, so it can\u{2019}t link anywhere else. \
     Clear its link first, or turn enlarging off.";

/// `block` (an image) with `edit` made; `Err` says why the input can't be kept.
pub(super) fn edit_image(block: &Block, edit: ImageEdit) -> Result<Block, String> {
    let mut block = block.clone();
    let BlockKind::Image {
        media,
        alt,
        caption,
        align,
        href,
        width,
        enlarge,
    } = &mut block.kind
    else {
        return Err("this figure isn't an image".to_owned());
    };
    match edit {
        ImageEdit::Alt(text) => *alt = text.trim().to_owned(),
        ImageEdit::Caption(text) => *caption = recaption(caption, &text),
        ImageEdit::Align(choice) => *align = choice.map(str::to_owned),
        ImageEdit::Href(text) => {
            let text = text.trim();
            if *enlarge && !text.is_empty() {
                return Err(ENLARGE_OR_LINK.to_owned());
            }
            if text.is_empty() {
                *href = None;
            } else if ferropress_core::is_safe_href(text) {
                *href = Some(text.to_owned());
            } else {
                return Err(format!(
                    "\u{201c}{text}\u{201d} isn't a link a page can use."
                ));
            }
        }
        ImageEdit::Width(text) => *width = parse_width(&text)?,
        ImageEdit::Enlarge(on) => {
            if on && href.is_some() {
                return Err(ENLARGE_OR_LINK.to_owned());
            }
            *enlarge = on;
        }
        ImageEdit::Media { url, alt: new_alt } => {
            let token = ferropress_core::media_token_from_url(&url)
                .ok_or_else(|| "That picture isn't in the media library.".to_owned())?;
            *media = token.to_owned();
            if !new_alt.trim().is_empty() {
                *alt = new_alt.trim().to_owned();
            }
        }
    }
    Ok(block)
}

/// A width typed in pixels: empty is the picture's natural width.
fn parse_width(text: &str) -> Result<Option<u32>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let out_of_range = || {
        format!(
            "The width is a number of pixels from {} to {}, or empty for the picture's own width.",
            IMAGE_WIDTH_RANGE.start(),
            IMAGE_WIDTH_RANGE.end()
        )
    };
    let width: u32 = text.parse().map_err(|_| out_of_range())?;
    if IMAGE_WIDTH_RANGE.contains(&width) {
        Ok(Some(width))
    } else {
        Err(out_of_range())
    }
}

/// A gallery's columns as its select shows them: `""` is the theme's choice.
pub(super) fn columns_value(block: &Block) -> String {
    match block.kind {
        BlockKind::Gallery {
            columns: Some(n), ..
        } => n.to_string(),
        _ => String::new(),
    }
}

/// Whether a gallery's pictures enlarge on click, as its checkbox shows it.
pub(super) fn gallery_enlarges(block: &Block) -> bool {
    matches!(block.kind, BlockKind::Gallery { enlarge: true, .. })
}

/// The values the columns select offers, the theme's choice first.
pub(super) fn column_choices() -> Vec<(String, String)> {
    std::iter::once((String::new(), "Theme\u{2019}s choice".to_owned()))
        .chain(GALLERY_COLUMNS_RANGE.map(|n| (n.to_string(), n.to_string())))
        .collect()
}

/// One change to a gallery.
#[derive(Clone, Debug)]
pub(super) enum GalleryEdit {
    /// The select's value (see [`columns_value`]).
    Columns(String),
    /// Whether its pictures enlarge on click. Its images then leave it to the gallery:
    /// their own setting is cleared, so the gallery's turns it on or off for them all.
    Enlarge(bool),
    /// Add an image at the end.
    Add(Block),
    /// Take out the image with this uid.
    Remove(String),
    /// Move the image with this uid one place (`-1` earlier, `1` later).
    Shift(String, isize),
    /// Edit the image with this uid.
    Image(String, ImageEdit),
}

/// `block` (a gallery) with `edit` made.
pub(super) fn edit_gallery(block: &Block, edit: GalleryEdit) -> Result<Block, String> {
    let mut block = block.clone();
    let BlockKind::Gallery { columns, enlarge } = &mut block.kind else {
        return Err("this figure isn't a gallery".to_owned());
    };
    let at = |children: &[Block], uid: &str| {
        children
            .iter()
            .position(|c| c.uid == uid)
            .ok_or_else(|| "That image is no longer in the gallery.".to_owned())
    };
    match edit {
        GalleryEdit::Columns(value) => {
            *columns = match value.parse::<u8>() {
                Ok(n) if GALLERY_COLUMNS_RANGE.contains(&n) => Some(n),
                _ => None,
            };
        }
        GalleryEdit::Enlarge(on) => {
            *enlarge = on;
            for child in &mut block.children {
                if let BlockKind::Image { enlarge, .. } = &mut child.kind {
                    *enlarge = false;
                }
            }
        }
        GalleryEdit::Add(image) => block.children.push(image),
        GalleryEdit::Remove(uid) => {
            let i = at(&block.children, &uid)?;
            if block.children.len() == 1 {
                // A gallery holds at least one image (the server refuses an empty one).
                return Err(
                    "A gallery keeps at least one image; use Remove gallery to take it out."
                        .to_owned(),
                );
            }
            block.children.remove(i);
        }
        GalleryEdit::Shift(uid, by) => {
            let i = at(&block.children, &uid)?;
            let j = i
                .checked_add_signed(by)
                .filter(|j| *j < block.children.len());
            if let Some(j) = j {
                block.children.swap(i, j);
            }
        }
        GalleryEdit::Image(uid, edit) => {
            let i = at(&block.children, &uid)?;
            block.children[i] = edit_image(&block.children[i], edit)?;
        }
    }
    Ok(block)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_core::block::InlineRun;
    use ferropress_editor_bridge::figure_edit::{gallery_of, image_from_media_url};

    fn image() -> Block {
        image_from_media_url("/media/0a1b", "a dot").unwrap()
    }

    #[test]
    fn each_image_field_is_kept_as_typed() {
        let mut b = image();
        b = edit_image(&b, ImageEdit::Align(Some("wide"))).unwrap();
        b = edit_image(&b, ImageEdit::Href(" https://example.com/x ".into())).unwrap();
        b = edit_image(&b, ImageEdit::Width("640".into())).unwrap();
        b = edit_image(&b, ImageEdit::Caption("line one\nline two".into())).unwrap();
        b = edit_image(&b, ImageEdit::Alt(" a red dot ".into())).unwrap();
        let view = image_view(&b).unwrap();
        assert_eq!(
            view,
            ImageView {
                media: "0a1b".into(),
                alt: "a red dot".into(),
                caption: "line one\nline two".into(),
                align: Some("wide".into()),
                href: "https://example.com/x".into(),
                width: "640".into(),
                enlarge: false,
            }
        );
        b.validate_as_tree();
        // Emptying a field clears it.
        b = edit_image(&b, ImageEdit::Href(String::new())).unwrap();
        b = edit_image(&b, ImageEdit::Width(" ".into())).unwrap();
        b = edit_image(&b, ImageEdit::Align(None)).unwrap();
        let view = image_view(&b).unwrap();
        assert_eq!(
            (view.href, view.width, view.align),
            (String::new(), String::new(), None)
        );
    }

    #[test]
    fn a_bad_link_or_width_is_refused_and_changes_nothing() {
        let b = image();
        assert!(edit_image(&b, ImageEdit::Href("javascript:alert(1)".into())).is_err());
        for width in ["0", "10001", "-5", "wide"] {
            assert!(
                edit_image(&b, ImageEdit::Width(width.into())).is_err(),
                "{width}"
            );
        }
        assert!(
            edit_image(
                &b,
                ImageEdit::Media {
                    url: "https://x.test/a.png".into(),
                    alt: String::new()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn a_caption_edit_keeps_its_formatting() {
        let BlockKind::Image { .. } = image().kind else {
            unreachable!()
        };
        let mut b = image();
        if let BlockKind::Image { caption, .. } = &mut b.kind {
            *caption = vec![InlineRun {
                text: "Ann".into(),
                marks: vec!["bold".into()],
                href: None,
                new_window: false,
                color: None,
            }];
        }
        let b = edit_image(&b, ImageEdit::Caption("Anna".into())).unwrap();
        let BlockKind::Image { caption, .. } = &b.kind else {
            unreachable!()
        };
        assert_eq!(caption[0].marks, vec!["bold".to_owned()]);
    }

    #[test]
    fn replacing_the_picture_keeps_the_rest_and_the_alt_unless_given() {
        let b = edit_image(&image(), ImageEdit::Caption("kept".into())).unwrap();
        let b = edit_image(
            &b,
            ImageEdit::Media {
                url: "/media/ff00".into(),
                alt: String::new(),
            },
        )
        .unwrap();
        let view = image_view(&b).unwrap();
        assert_eq!(
            (
                view.media.as_str(),
                view.alt.as_str(),
                view.caption.as_str()
            ),
            ("ff00", "a dot", "kept")
        );
        let b = edit_image(
            &b,
            ImageEdit::Media {
                url: "/media/ee11".into(),
                alt: "new".into(),
            },
        )
        .unwrap();
        assert_eq!(image_view(&b).unwrap().alt, "new");
    }

    #[test]
    fn a_gallery_adds_moves_removes_and_edits_its_images() {
        let (a, b) = (image(), image());
        let (ua, ub) = (a.uid.clone(), b.uid.clone());
        let mut g = gallery_of(vec![a]);
        g = edit_gallery(&g, GalleryEdit::Add(b)).unwrap();
        g = edit_gallery(&g, GalleryEdit::Shift(ub.clone(), -1)).unwrap();
        assert_eq!(g.children[0].uid, ub);
        // Past either end is no move.
        g = edit_gallery(&g, GalleryEdit::Shift(ub.clone(), -1)).unwrap();
        assert_eq!(g.children[0].uid, ub);
        g = edit_gallery(
            &g,
            GalleryEdit::Image(ua.clone(), ImageEdit::Caption("two".into())),
        )
        .unwrap();
        assert_eq!(image_view(&g.children[1]).unwrap().caption, "two");
        g = edit_gallery(&g, GalleryEdit::Columns("4".into())).unwrap();
        assert_eq!(columns_value(&g), "4");
        g = edit_gallery(&g, GalleryEdit::Columns(String::new())).unwrap();
        assert_eq!(columns_value(&g), "");
        g = edit_gallery(&g, GalleryEdit::Remove(ub.clone())).unwrap();
        assert_eq!(g.children.len(), 1);
        assert!(edit_gallery(&g, GalleryEdit::Remove(ub)).is_err());
        // The last image stays: an empty gallery is a tree the server refuses.
        assert!(edit_gallery(&g, GalleryEdit::Remove(ua)).is_err());
        assert_eq!(g.children.len(), 1);
        g.validate_as_tree();
    }

    #[test]
    fn an_image_enlarges_or_links_never_both() {
        let mut b = edit_image(&image(), ImageEdit::Enlarge(true)).unwrap();
        assert!(image_view(&b).unwrap().enlarge);
        b.validate_as_tree();
        // A link can't be added to a picture that enlarges, and an empty one is no link.
        assert!(edit_image(&b, ImageEdit::Href("https://example.com/".into())).is_err());
        b = edit_image(&b, ImageEdit::Href("  ".into())).unwrap();
        assert!(image_view(&b).unwrap().href.is_empty());
        b = edit_image(&b, ImageEdit::Enlarge(false)).unwrap();
        b = edit_image(&b, ImageEdit::Href("https://example.com/".into())).unwrap();
        // Nor can a linked picture start enlarging; it keeps its link.
        let err = edit_image(&b, ImageEdit::Enlarge(true)).unwrap_err();
        assert!(err.contains("Clear its link first"), "{err}");
        let view = image_view(&b).unwrap();
        assert!(!view.enlarge);
        assert_eq!(view.href, "https://example.com/");
        b.validate_as_tree();
    }

    #[test]
    fn a_gallery_enlarges_for_all_its_images() {
        let mut own = image();
        if let BlockKind::Image { enlarge, .. } = &mut own.kind {
            *enlarge = true;
        }
        let mut g = gallery_of(vec![own, image()]);
        assert!(!gallery_enlarges(&g));
        g = edit_gallery(&g, GalleryEdit::Enlarge(true)).unwrap();
        assert!(gallery_enlarges(&g));
        // The images leave it to the gallery, so turning it off turns it off for all.
        assert!(g.children.iter().all(|c| !image_view(c).unwrap().enlarge));
        g = edit_gallery(&g, GalleryEdit::Enlarge(false)).unwrap();
        assert!(!gallery_enlarges(&g));
        assert!(g.children.iter().all(|c| !image_view(c).unwrap().enlarge));
        g.validate_as_tree();
    }

    #[test]
    fn the_column_choices_are_the_ones_a_gallery_can_hold() {
        let choices = column_choices();
        assert_eq!(choices[0].0, "");
        assert_eq!(choices.len(), 1 + GALLERY_COLUMNS_RANGE.count());
    }

    trait ValidateAsTree {
        fn validate_as_tree(&self);
    }

    impl ValidateAsTree for Block {
        /// What the card makes is a block the server takes.
        fn validate_as_tree(&self) {
            ferropress_core::block::BlockTree::from_blocks(vec![self.clone()])
                .validate()
                .unwrap();
        }
    }
}
