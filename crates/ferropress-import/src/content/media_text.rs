//! `core/media-text` (a picture or video beside blocks) → a layout of two cells.
//!
//! The media cell takes `mediaWidth` percent of the row (WordPress's 50 when the block
//! saves none) and the content cell the rest; `mediaPosition: right` puts the content
//! cell first. `verticalAlignment` becomes the layout's `align` (centred when unset, as
//! WordPress draws it), `isStackedOnMobile: false` a layout that never stacks, and a wide
//! or full `align` the layout's `width`. An attribute at its default is not saved, and
//! both of those defaults have changed between WordPress versions, so an absent one is
//! read from the wrapper's class, which every version writes. What a layout doesn't say is reported
//! (`layout_setting_dropped`): a picture cropped to fill its side, its link's new window,
//! and that a right-hand picture comes after its text once stacked, where WordPress puts
//! it first.

use ferropress_core::{Block, SizeUse};
use scraper::{ElementRef, Html};
use serde_json::Value;

use super::figures::{ImageHint, align_from_classes};
use super::gutenberg::{GBlock, Inner};
use super::html::{Flow, Mode};
use super::layout::{Settings, cell, size, vertical_alignment};
use super::{Converter, block_with};
use crate::report::{Issue, Level};

/// The media's share of the row when the block saves none, in percent.
const MEDIA_WIDTH_DEFAULT: &str = "50%";

impl Converter<'_, '_> {
    pub(super) fn media_text_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        // WordPress draws the featured image when the page is shown, beside whatever
        // media the block also saved (which is kept). Nothing saved holds it, so it is
        // said here, whatever becomes of the layout.
        if shows_featured_image(b) {
            self.issue(
                Issue::new(
                    Level::Warning,
                    "block_unsupported",
                    "a media-text block was set to show the entry's featured image, which is not shown \
                     there now; its text, and any picture or video of its own, were kept",
                )
                .with_detail(b.opener()),
            );
        }
        if let Some(why) = self.cannot_lay_out(2, "blocks") {
            return self.flatten(b, &why, out);
        }
        let on_right = b.attr_str("mediaPosition") == Some("right");
        let saved = saved_classes(b);
        let stacks = match (b.attrs.get("isStackedOnMobile"), &saved) {
            (Some(Value::Bool(stacks)), _) => *stacks,
            // WordPress 5.0 to 5.3 stacked a block only when told to.
            (_, Some(saved)) => saved.stacks,
            (_, None) => true,
        };
        let settings = Settings {
            align: Some(vertical_alignment(b).unwrap_or("center").to_owned()),
            stack: (!stacks).then(|| "never".to_owned()),
            width: self.layout_width(b).or_else(|| {
                // Wide was the default before WordPress 6.3.
                let unsaid = self.layouts == 0 && b.attrs.get("align").is_none();
                saved.and_then(|s| s.width).filter(|_| unsaid)
            }),
            ..Settings::default()
        };
        if on_right && stacks {
            self.setting_dropped(
                b,
                "a media-text block's picture is on the right: stacked on a narrow screen it \
                 comes after the text, where WordPress put it first"
                    .to_owned(),
            );
        }
        if b.attrs.get("imageFill") == Some(&Value::Bool(true)) {
            self.setting_dropped(
                b,
                "a media-text block's picture was cropped to fill its side; it is shown whole"
                    .to_owned(),
            );
        }

        // The block's own HTML is the media's figure and the wrappers around the content:
        // the figure goes to the media cell, and whatever else there is stays content.
        let mut figure = None;
        let pieces: Vec<Inner> = b
            .inner
            .iter()
            .map(|piece| match piece {
                Inner::Html(html) if figure.is_none() => match cut_figure(html) {
                    Some((media, rest)) => {
                        figure = Some(media);
                        Inner::Html(rest)
                    }
                    None => piece.clone(),
                },
                _ => piece.clone(),
            })
            .collect();
        let width = self.media_width(b);
        let media = self.inside("the media of a media-text block", |conv| {
            conv.media_of(b, figure.as_deref())
        });
        let text = self.inside("the text of a media-text block", |conv| {
            let mut content = Vec::new();
            for piece in &pieces {
                match piece {
                    Inner::Block(inner) => conv.map_block(inner, &mut content),
                    Inner::Html(_) => conv.walk_html(piece, &mut content),
                }
            }
            content
        });
        let mut cells = vec![cell(Some(width), None, media), cell(None, None, text)];
        if on_right {
            cells.reverse();
        }
        let mut layout = block_with(settings.into_kind(), cells);
        layout.style = self.block_style(b, "layout");
        self.media_text = true;
        out.push(layout);
    }

    /// The media's share of the row, as the cell's size.
    fn media_width(&mut self, b: &GBlock) -> String {
        let raw = match b.attrs.get("mediaWidth") {
            Some(Value::Number(n)) => format!("{n}%"),
            Some(Value::String(s)) if !s.trim().is_empty() => {
                format!("{}%", s.trim().trim_end_matches('%'))
            }
            _ => return MEDIA_WIDTH_DEFAULT.to_owned(),
        };
        // All of the row would leave the content none.
        let parsed = match size(&raw, SizeUse::Track) {
            Ok(share) if share == "100%" => Err("it leaves no room for the text".to_owned()),
            other => other,
        };
        parsed.unwrap_or_else(|why| {
            self.setting_dropped(
                b,
                format!("a media-text block's media width {raw:?} was not kept ({why}); it takes half the row"),
            );
            MEDIA_WIDTH_DEFAULT.to_owned()
        })
    }

    /// What the media's `figure` holds: the picture with its link, or a video as any
    /// video comes over. Nothing when the block has no media yet.
    fn media_of(&mut self, b: &GBlock, figure: Option<&str>) -> Vec<Block> {
        self.read_html(figure.unwrap_or_default(), |conv, doc| {
            conv.media_in(b, doc)
        })
        .unwrap_or_else(|text| text)
    }

    /// [`Self::media_of`], the figure parsed.
    fn media_in(&mut self, b: &GBlock, doc: &Html) -> Vec<Block> {
        let found = doc
            .root_element()
            .descendent_elements()
            .find(|e| matches!(e.value().name(), "img" | "video" | "audio" | "iframe"));
        let Some(media) = found else {
            // A `mediaType` alone says nothing was chosen: the editor leaves one behind.
            if b.attrs.get("mediaId").is_some() && !shows_featured_image(b) {
                self.unsupported(b, "its saved HTML holds no picture or video (its text was)");
            }
            return Vec::new();
        };
        if media.value().name() != "img" {
            let mut f = Flow::new(Mode::Html, &[]);
            self.media_element(media, &mut f);
            return f.out;
        }
        let anchor = media
            .ancestors()
            .filter_map(ElementRef::wrap)
            .find(|a| a.value().name() == "a");
        let link = anchor
            .and_then(|a| a.value().attr("href"))
            .and_then(|href| self.link(href));
        if link.is_some() && anchor.and_then(|a| a.value().attr("target")) == Some("_blank") {
            self.setting_dropped(
                b,
                "a media-text block's picture opened its link in a new window; it opens in the \
                 same one"
                    .to_owned(),
            );
        }
        let hint = ImageHint {
            id: b.attr_u64("mediaId"),
            link,
            ..ImageHint::default()
        };
        self.image(media, hint).into_blocks()
    }
}

/// Whether WordPress draws the entry's featured image in the block.
fn shows_featured_image(b: &GBlock) -> bool {
    b.attrs.get("useFeaturedImage") == Some(&Value::Bool(true))
}

/// What the classes of a block's saved wrapper say.
struct SavedClasses {
    /// `alignwide` or `alignfull`.
    width: Option<String>,
    stacks: bool,
}

/// The classes of the wrapper `b` was saved with, `None` when its HTML has none.
fn saved_classes(b: &GBlock) -> Option<SavedClasses> {
    let Some(Inner::Html(html)) = b.inner.first() else {
        return None;
    };
    // The wrapper's opening tag alone.
    let tag = &html[..=html.find('>')?];
    let doc = scraper::Html::parse_fragment(tag);
    let wrapper = doc.root_element().child_elements().next()?;
    Some(SavedClasses {
        width: align_from_classes(wrapper)
            .filter(|a| ferropress_core::LAYOUT_WIDTHS.contains(&a.as_str())),
        stacks: wrapper
            .value()
            .classes()
            .any(|c| c == "is-stacked-on-mobile"),
    })
}

/// `html`'s first `<figure>…</figure>`, and `html` without it.
fn cut_figure(html: &str) -> Option<(String, String)> {
    const CLOSE: &str = "</figure>";
    // ASCII lowercasing keeps every byte offset.
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<figure")?;
    let end = start + lower[start..].find(CLOSE)? + CLOSE.len();
    Some((
        html[start..end].to_owned(),
        format!("{}{}", &html[..start], &html[end..]),
    ))
}
