//! The Lightbox Block plugin's block (`lbb/lightbox`) → a Ferropress gallery.
//!
//! The block is self-closing: it saves no HTML, and everything it shows is in its
//! attributes. A gallery (`lightboxType: gallery`) is a list of `items`, each with a
//! `type`, the picture itself (`content`, an upload of the site), a `caption` (HTML)
//! and a `thumbnail`. The thumbnail is only what the grid shows, and the plugin's own
//! default is a demo picture on its vendor's site: it is never read, so never fetched.
//!
//! Each image item becomes an image of the gallery showing its `content`, as any
//! `<img>` with that `src` would ([`Converter::image`]: the attachment the file belongs
//! to, else the uploads file), linked to that full-size picture in the media library
//! and captioned with its caption. The gallery has the block's desktop column count (the plugin's default, 3,
//! when it has none). What the gallery can't hold is reported: an item that is not an
//! image, a picture that was not imported (`media_unresolved`, `external_image`, as
//! for any image), the masonry layout, and any other kind of lightbox.

use ferropress_core::{Block, BlockKind};
use serde_json::Value;

use super::Converter;
use super::figures::{ImageHint, ImageOutcome};
use super::font_size::worn::Text;
use super::gutenberg::GBlock;
use super::html::{Flow, Mode};
use crate::report::{Issue, Level};
use crate::urls::LinkTarget;

/// The block's name.
pub(crate) const BLOCK: &str = "lbb/lightbox";

/// The code of a lightbox gallery's item that was not imported (not an image, or with
/// no picture).
pub(crate) const LIGHTBOX_ITEM_DROPPED: &str = "lightbox_item_dropped";

/// The code of a lightbox gallery's masonry layout, shown as a grid.
pub(crate) const LIGHTBOX_LAYOUT_DROPPED: &str = "lightbox_layout_dropped";

/// The plugin's column count when the block saves none.
const DEFAULT_COLUMNS: u64 = 3;

/// One image item of the gallery, as read from the attributes.
struct Item<'b> {
    /// The picture's URL (`content`), trimmed.
    src: &'b str,
    /// Its caption, as HTML.
    caption: &'b str,
}

impl Converter<'_, '_> {
    /// `lbb/lightbox`: a gallery of its image items; any other kind of lightbox is
    /// reported and left out.
    pub(super) fn lightbox_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let kind = b.attr_str("lightboxType").unwrap_or_default().trim();
        if kind != "gallery" {
            let what = if kind.is_empty() {
                "it says no lightbox type".to_owned()
            } else {
                format!("its lightbox type `{kind}` is not imported (only a gallery is)")
            };
            return self.unsupported(b, &what);
        }
        let items = self.lightbox_items(b);
        if items.is_empty() {
            // Left out, as a converter before 17 left it: nothing to convert again for.
            return self.unsupported(b, "its gallery holds no pictures");
        }
        // Its pictures come over, as images or links: what a converter before 17 lost.
        self.lightbox = true;
        let mut images = Vec::new();
        let mut after = Vec::new();
        for item in &items {
            let mut moved = Vec::new();
            let caption = self.lightbox_caption(item.caption, &mut moved);
            match self.lightbox_image(item.src, caption) {
                ImageOutcome::Image(img) => images.push(img),
                ImageOutcome::Fallback(bs) => after.extend(bs),
            }
            after.extend(moved);
        }
        let masonry = b
            .attr_str("layout")
            .is_some_and(|l| l.trim().eq_ignore_ascii_case("masonry"));
        if masonry && !images.is_empty() {
            self.issue(
                Issue::new(
                    Level::Note,
                    LIGHTBOX_LAYOUT_DROPPED,
                    "a lightbox gallery's masonry layout is shown as an even grid",
                )
                .with_detail(b.opener()),
            );
        }
        let mut f = Flow::new(Mode::Html, &[]);
        self.push_gallery(images, Some(lightbox_columns(b)), None, &mut f);
        out.extend(f.out);
        out.extend(after);
    }

    /// The gallery's image items, in order; each other item reported.
    fn lightbox_items<'b>(&mut self, b: &'b GBlock) -> Vec<Item<'b>> {
        let Some(items) = b.attrs.get("items").and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (n, item) in items.iter().enumerate() {
            let field = |key: &str| item.get(key).and_then(Value::as_str).map(str::trim);
            let content = field("content").unwrap_or_default();
            // The plugin shows an item with no type by its thumbnail alone: no picture.
            let kind = field("type").unwrap_or_default();
            let problem = if kind.is_empty() {
                Some(format!(
                    "item {} of a lightbox gallery says no type and was left out",
                    n + 1
                ))
            } else if !kind.eq_ignore_ascii_case("image") {
                Some(format!(
                    "item {} of a lightbox gallery, a `{kind}`, was not imported (a gallery holds pictures only)",
                    n + 1
                ))
            } else if content.is_empty() {
                Some(format!(
                    "item {} of a lightbox gallery names no picture and was left out",
                    n + 1
                ))
            } else {
                None
            };
            match problem {
                Some(message) => {
                    let detail = if content.is_empty() {
                        b.opener()
                    } else {
                        content
                    };
                    self.issue(
                        Issue::new(Level::Warning, LIGHTBOX_ITEM_DROPPED, message)
                            .with_detail(detail),
                    );
                }
                None => out.push(Item {
                    src: content,
                    caption: field("caption").unwrap_or_default(),
                }),
            }
        }
        out
    }

    /// An item's caption, read as the HTML it is (the plugin shows it so). What it
    /// holds that is not caption text (a list, an image) goes to `after`.
    fn lightbox_caption(&mut self, html: &str, after: &mut Vec<Block>) -> Text {
        if html.is_empty() {
            return Text::default();
        }
        let f = Flow::new(Mode::Html, &[]);
        let read = self.read_html(html, |conv, doc| {
            let mut moved = Vec::new();
            let text = conv.caption_runs(doc.root_element(), &f, &mut moved);
            (conv.bare(text), moved)
        });
        match read {
            Ok((runs, moved)) => {
                after.extend(moved);
                Text::settled(runs)
            }
            // Nested past the limit: its words, as paragraphs.
            Err(text) => {
                after.extend(text);
                Text::default()
            }
        }
    }

    /// The image showing `src` (as an `<img>` with that `src` would), linked to its
    /// full-size picture in the media library, with the alt text of the attachment it is a file of.
    fn lightbox_image(&mut self, src: &str, caption: Text) -> ImageOutcome {
        let alt = match self.ctx.urls.classify(src) {
            Some(LinkTarget::Media { attachment, .. }) => self
                .ctx
                .attachments
                .get(&attachment)
                .map(|a| a.alt.trim().to_owned())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let html = format!(
            "<img src=\"{}\" alt=\"{}\">",
            attribute(src),
            attribute(&alt)
        );
        let mut caption = Some(caption);
        let read = self.read_html(&html, |conv, doc| {
            let img = doc
                .root_element()
                .descendent_elements()
                .find(|e| e.value().name() == "img")?;
            let hint = ImageHint {
                caption: caption.take().unwrap_or_default(),
                ..ImageHint::default()
            };
            Some(conv.image(img, hint))
        });
        match read {
            // It enlarges on click, as the plugin shows it: only a picture that is kept
            // enlarges, so one that isn't is reported once. Every picture of the gallery
            // enlarging, `push_gallery` makes the gallery enlarge in their place.
            Ok(Some(ImageOutcome::Image(mut img))) => {
                if let BlockKind::Image { enlarge, .. } = &mut img.kind {
                    *enlarge = true;
                }
                ImageOutcome::Image(img)
            }
            Ok(Some(fallback)) => fallback,
            // Only past the nesting limit is there no `<img>` to read.
            Ok(None) | Err(_) => {
                let mut out = Vec::new();
                if let Some(c) = caption.filter(|c| !c.is_empty()) {
                    out.push(self.paragraph(c));
                }
                self.issue(
                    Issue::new(
                        Level::Warning,
                        LIGHTBOX_ITEM_DROPPED,
                        "a lightbox gallery's picture nested too deep to read was left out",
                    )
                    .with_detail(src),
                );
                ImageOutcome::Fallback(out)
            }
        }
    }
}

/// `value` as the text of a double-quoted HTML attribute.
fn attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

/// The block's desktop column count (`columns: {"desktop": 3, …}`, or a bare number),
/// else the plugin's default.
fn lightbox_columns(b: &GBlock) -> u8 {
    let columns = match b.attrs.get("columns") {
        Some(Value::Object(by_device)) => by_device.get("desktop"),
        other => other,
    };
    let n = columns
        .and_then(|v| match v {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        })
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_COLUMNS);
    u8::try_from(n.min(8)).unwrap_or(8)
}
