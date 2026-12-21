//! Galleries: a block-editor gallery's images, or a gallery written as HTML (an old
//! block-editor gallery, a classic one), → a Ferropress gallery block wearing the
//! gallery block's style.

use ferropress_core::{Block, BlockKind};
use scraper::{CaseSensitivity, ElementRef};

use super::figures::{ImageHint, ImageOutcome};
use super::gutenberg::GBlock;
use super::html::Flow;
use super::{Converter, block_with};

const NO_CASE: CaseSensitivity = CaseSensitivity::AsciiCaseInsensitive;

impl Converter<'_, '_> {
    /// A gallery written as HTML (an old block-editor gallery, a classic one): one
    /// image per `<img>`, each with the caption and link of its own item. `look` is the
    /// gallery block it was saved by, if any ([`Self::push_gallery`]).
    pub(crate) fn gallery_from_html(
        &mut self,
        gallery: ElementRef,
        columns: Option<u8>,
        look: Option<&GBlock>,
        f: &mut Flow,
    ) {
        let mut images = Vec::new();
        let mut leftovers = Vec::new();
        let imgs: Vec<_> = gallery
            .descendent_elements()
            .filter(|e| e.value().name() == "img")
            .collect();
        for img in imgs {
            // The item is the nearest figure / list item / dl inside the gallery.
            let item = img
                .ancestors()
                .filter_map(ElementRef::wrap)
                .take_while(|a| a.id() != gallery.id())
                .find(|a| matches!(a.value().name(), "figure" | "li" | "dl"));
            let caption = item
                .and_then(|i| {
                    i.descendent_elements().find(|e| {
                        matches!(e.value().name(), "figcaption" | "dd")
                            || e.value().has_class("wp-caption-text", NO_CASE)
                    })
                })
                .map(|c| self.caption_runs(c, f, &mut leftovers))
                .unwrap_or_default();
            let link = img
                .ancestors()
                .filter_map(ElementRef::wrap)
                .take_while(|a| a.id() != gallery.id())
                .find(|a| a.value().name() == "a")
                .and_then(|a| self.image_link(a));
            let hint = ImageHint {
                caption,
                link,
                ..ImageHint::default()
            };
            match self.image(img, hint) {
                ImageOutcome::Image(b) => images.push(b),
                ImageOutcome::Fallback(bs) => leftovers.extend(bs),
            }
        }
        self.push_gallery(images, columns, look, f);
        f.out.extend(leftovers);
        let caption = gallery.child_elements().find(|c| {
            c.value().name() == "figcaption"
                && !c.value().has_class("blocks-gallery-item__caption", NO_CASE)
        });
        if let Some(cap) = caption {
            self.caption_paragraph(cap, f);
        }
    }

    /// A gallery block from its images (nothing when there are none), wearing the
    /// style of `look`, the gallery block it came from (when it came from one).
    ///
    /// It enlarges on click when its block says so (`"linkTo":"lightbox"`, WordPress
    /// 6.4+), or when every image in it does; its images then leave the setting to it, so
    /// the gallery's own toggle turns it off for them all.
    pub(crate) fn push_gallery(
        &mut self,
        mut images: Vec<Block>,
        columns: Option<u8>,
        look: Option<&GBlock>,
        f: &mut Flow,
    ) {
        if images.is_empty() {
            if let Some(b) = look {
                self.look_not_kept(b, "gallery");
            }
            return;
        }
        let columns = columns.map(|c| c.clamp(1, 8));
        let enlarge = look.is_some_and(|b| b.attr_str("linkTo") == Some("lightbox"))
            || images.iter().all(enlarges);
        if enlarge {
            for image in &mut images {
                if let BlockKind::Image { enlarge, .. } = &mut image.kind {
                    *enlarge = false;
                }
            }
        }
        let mut gallery = block_with(BlockKind::Gallery { columns, enlarge }, images);
        gallery.style = look.and_then(|b| self.block_style(b, "gallery"));
        f.out.push(gallery);
    }
}

/// Whether `image`, an image block, enlarges on click.
fn enlarges(image: &Block) -> bool {
    matches!(image.kind, BlockKind::Image { enlarge: true, .. })
}

/// `columns-3` (block editor) or `gallery-columns-3` (classic) → 3.
pub(crate) fn columns_from_classes(el: ElementRef) -> Option<u8> {
    el.value().classes().find_map(|c| {
        c.strip_prefix("gallery-columns-")
            .or_else(|| c.strip_prefix("columns-"))
            .and_then(|n| n.parse().ok())
    })
}
