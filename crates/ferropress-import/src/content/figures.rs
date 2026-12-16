//! Images, galleries, figures, tables and media elements.
//!
//! An image becomes an `Image` block only when its picture is an imported media
//! item: the attachment named by the block editor's `id` (or the `wp-image-N`
//! class classic content carries), else the uploads file its `src` names. An image
//! Ferropress cannot hold — hotlinked from another site, or an upload that was not
//! imported — becomes a link to where it was, with a report line, rather than
//! vanishing.

use ferropress_core::{Block, BlockKind, IMAGE_ALIGNMENTS, IMAGE_WIDTH_RANGE, InlineRun};
use scraper::{CaseSensitivity, ElementRef};

use super::embeds;
use super::html::{Flow, sole_image};
use super::inline::{Runs, Style};
use super::{Converter, block, block_with};
use crate::report::{Issue, Level};
use crate::urls::LinkTarget;

/// What a block's attributes (or a shortcode's) say about an image, over what its
/// HTML says.
#[derive(Debug, Clone, Default)]
pub(crate) struct ImageHint {
    /// The attachment id.
    pub(crate) id: Option<u64>,
    /// `left`, `right`, `center`, `wide`, `full` (WordPress's `none` is `None`).
    pub(crate) align: Option<String>,
    pub(crate) width: Option<u32>,
    pub(crate) caption: Vec<InlineRun>,
    /// The link the picture opens, already rewritten.
    pub(crate) link: Option<String>,
}

/// An image, or what stands in for one Ferropress could not hold.
pub(crate) enum ImageOutcome {
    Image(Block),
    Fallback(Vec<Block>),
}

impl ImageOutcome {
    pub(crate) fn into_blocks(self) -> Vec<Block> {
        match self {
            ImageOutcome::Image(b) => vec![b],
            ImageOutcome::Fallback(bs) => bs,
        }
    }
}

const NO_CASE: CaseSensitivity = CaseSensitivity::AsciiCaseInsensitive;

/// The longest image URL the import fetches from (and keys a media item by).
pub const MAX_EXTERNAL_URL: usize = 2048;

/// `src` as the URL of an image on another site that an import may fetch: `http(s)`
/// or protocol-relative (taken as `https`), not on the old site, safe as a link, and
/// at most [`MAX_EXTERNAL_URL`] long. `None` for anything else.
pub(crate) fn external_url(src: &str, urls: &crate::urls::UrlIndex) -> Option<String> {
    let src = src.trim();
    let lower = src.to_ascii_lowercase();
    let url = if lower.starts_with("https://") || lower.starts_with("http://") {
        src.to_owned()
    } else if src.starts_with("//") {
        format!("https:{src}")
    } else {
        return None;
    };
    (url.len() <= MAX_EXTERNAL_URL
        && ferropress_core::is_safe_href(&url)
        && urls.site().local(&url).is_none())
    .then_some(url)
}

impl Converter<'_, '_> {
    /// An `<img>` outside a figure (with the link around it, if any).
    pub(crate) fn loose_image(&mut self, img: ElementRef, link: Option<String>, f: &mut Flow) {
        let hint = ImageHint {
            align: align_from_classes(img),
            link,
            ..ImageHint::default()
        };
        let outcome = self.image(img, hint);
        f.out.extend(outcome.into_blocks());
    }

    /// Whether an `<img>` is a tracking pixel: hosted on another site (`http(s)` or
    /// protocol-relative, not the old site's) and declared 1×1 or 0×0 by its `width`
    /// and `height` attributes. Such an image is there to be fetched, not seen. One that
    /// names an attachment (a `wp-image-N` class, a `data-id`) is never one: it is kept
    /// for the converter to resolve as that attachment's image.
    pub(crate) fn tracking_pixel(&self, img: ElementRef) -> bool {
        let el = img.value();
        let src = el.attr("src").unwrap_or_default().trim();
        let lower = src.to_ascii_lowercase();
        let web = lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("//");
        let size = |attr: &str| {
            el.attr(attr)
                .map(|v| v.trim().trim_end_matches("px").trim())
                .and_then(|v| v.parse::<u32>().ok())
        };
        let tiny =
            matches!((size("width"), size("height")), (Some(w), Some(h)) if w == h && w <= 1);
        // One that names an attachment is that attachment's image, whatever its size.
        let names_attachment =
            attachment_id_from_classes(img).is_some() || el.attr("data-id").is_some();
        web && tiny && !names_attachment && self.ctx.urls.site().local(src).is_none()
    }

    /// Remove a tracking pixel ([`Self::tracking_pixel`]), saying so. Nothing stands in
    /// for it, and the text around it stays one paragraph.
    pub(crate) fn drop_tracking_pixel(&mut self, img: ElementRef) {
        let src = img.value().attr("src").unwrap_or_default().trim();
        self.issue(
            Issue::new(
                Level::Note,
                crate::report::TRACKING_PIXEL_DROPPED,
                "an external 1×1 image (a tracking pixel) was removed",
            )
            .with_detail(src),
        );
    }

    /// Build an image from an `<img>` and what is known about it.
    pub(crate) fn image(&mut self, img: ElementRef, hint: ImageHint) -> ImageOutcome {
        if hint.id.is_none() && self.tracking_pixel(img) {
            // Met in a figure, a gallery or an image block: only its caption is kept.
            self.drop_tracking_pixel(img);
            let caption = if hint.caption.is_empty() {
                Vec::new()
            } else {
                vec![block(BlockKind::Paragraph {
                    runs: hint.caption,
                    align: None,
                })]
            };
            return ImageOutcome::Fallback(caption);
        }
        let el = img.value();
        let src = el.attr("src").unwrap_or_default().trim().to_owned();
        let target = (!src.is_empty())
            .then(|| self.ctx.urls.classify(&src))
            .flatten();
        if let Some(t) = &target {
            self.used(t);
        }
        let id = hint
            .id
            .or_else(|| attachment_id_from_classes(img))
            .or_else(|| el.attr("data-id").and_then(|v| v.trim().parse().ok()))
            .filter(|id| self.ctx.attachments.contains_key(id));
        let token = id
            .and_then(|id| self.ctx.resolve.media(id))
            .or_else(|| match &target {
                Some(LinkTarget::Media { attachment, .. }) => self.ctx.resolve.media(*attachment),
                Some(LinkTarget::Upload { file }) => self.ctx.resolve.upload(file),
                _ => None,
            });
        // An image from another site is the media item fetched from it, when the
        // import fetched one.
        let external = (token.is_none() && target.is_none())
            .then(|| external_url(&src, self.ctx.urls))
            .flatten();
        let token = match (token, &external) {
            (Some(t), _) => Some(t),
            (None, Some(url)) => {
                if !self.external_images.contains(url) {
                    self.external_images.push(url.clone());
                }
                let fetched = self.ctx.resolve.external(url);
                if fetched.is_some() {
                    self.issue(
                        Issue::new(
                            Level::Note,
                            crate::report::EXTERNAL_IMAGE_FETCHED,
                            "an image from another site is shown from the media item fetched from it",
                        )
                        .with_detail(url),
                    );
                }
                fetched
            }
            (None, None) => None,
        };
        let alt = el.attr("alt").unwrap_or_default().trim().to_owned();
        let Some(media) = token else {
            return ImageOutcome::Fallback(self.image_fallback(
                &src,
                target.is_some(),
                &alt,
                hint.caption,
            ));
        };
        let width = hint.width.or_else(|| {
            el.attr("width")
                .and_then(|w| w.trim().trim_end_matches("px").parse().ok())
        });
        let href = hint.link.filter(|h| {
            let ok = ferropress_core::is_safe_href(h);
            if !ok {
                self.issue(
                    Issue::new(
                        Level::Warning,
                        "unsafe_link_dropped",
                        "an image's unsafe link was removed",
                    )
                    .with_detail(h),
                );
            }
            ok
        });
        ImageOutcome::Image(block(BlockKind::Image {
            media,
            alt,
            caption: hint.caption,
            align: hint
                .align
                .filter(|a| IMAGE_ALIGNMENTS.contains(&a.as_str())),
            href,
            width: width.filter(|w| IMAGE_WIDTH_RANGE.contains(w)),
        }))
    }

    /// A link to an image Ferropress does not hold (and its caption).
    fn image_fallback(
        &mut self,
        src: &str,
        on_old_site: bool,
        alt: &str,
        caption: Vec<InlineRun>,
    ) -> Vec<Block> {
        let (code, message) = if on_old_site {
            (
                "media_unresolved",
                "an image whose file was not imported became a link to where it was",
            )
        } else {
            (
                "external_image",
                "an image from another site (Ferropress shows only its own media) became a link to it",
            )
        };
        self.issue(Issue::new(Level::Warning, code, message).with_detail(src));
        let mut out = Vec::new();
        if ferropress_core::is_safe_href(src) && !src.is_empty() {
            let text = if alt.is_empty() {
                src.to_owned()
            } else {
                alt.to_owned()
            };
            out.push(block(BlockKind::Paragraph {
                runs: vec![InlineRun {
                    text,
                    marks: Vec::new(),
                    href: Some(src.to_owned()),
                }],
                align: None,
            }));
        }
        if !caption.is_empty() {
            out.push(block(BlockKind::Paragraph {
                runs: caption,
                align: None,
            }));
        }
        out
    }

    /// The runs of a caption element. Anything block-level inside it (a list, an
    /// image) is not caption text: it goes to `after`, for the caller to place
    /// after what the caption belongs to.
    pub(crate) fn caption_runs(
        &mut self,
        el: ElementRef,
        f: &Flow,
        after: &mut Vec<Block>,
    ) -> Vec<InlineRun> {
        let mut cap = f.nested();
        self.inline_children(*el, &Style::default(), &mut cap);
        let mut runs = cap.runs.take();
        if !cap.out.is_empty() {
            // Text after a block inside the caption was flushed into `cap.out` as
            // paragraphs too; it all goes after, in order.
            self.issue(Issue::new(
                Level::Note,
                "layout_flattened",
                "block content inside a caption was moved after what the caption belongs to",
            ));
            if !runs.is_empty() {
                cap.out.push(block(BlockKind::Paragraph {
                    runs: std::mem::take(&mut runs),
                    align: None,
                }));
            }
            after.extend(cap.out);
        }
        runs
    }

    /// A `<figure>`: an image, a gallery, an embed, a table, a pull quote, or just
    /// a wrapper.
    pub(crate) fn figure(&mut self, fig: ElementRef, f: &mut Flow) {
        let el = fig.value();
        let caption_el = fig
            .child_elements()
            .find(|c| c.value().name() == "figcaption");
        let images = fig
            .descendent_elements()
            .filter(|e| e.value().name() == "img")
            .count();
        let gallery_class =
            el.has_class("wp-block-gallery", NO_CASE) || el.has_class("gallery", NO_CASE);
        if images > 0 && only_images(fig) && (gallery_class || images > 1) {
            self.gallery_from_html(fig, columns_from_classes(fig), f);
            return;
        }
        if el.has_class("wp-block-embed", NO_CASE) {
            let url: String = fig
                .descendent_elements()
                .find(|e| e.value().has_class("wp-block-embed__wrapper", NO_CASE))
                .map(|w| w.text().collect())
                .unwrap_or_default();
            let url = url.trim();
            if !url.is_empty() {
                let provider = embeds::provider_from_classes(el.attr("class").unwrap_or_default())
                    .unwrap_or_else(|| embeds::provider_from_url(url));
                self.embed(&provider, url, f);
                if let Some(cap) = caption_el {
                    self.caption_paragraph(cap, f);
                }
                return;
            }
        }
        if images == 1 && only_images(fig) {
            let img = fig
                .descendent_elements()
                .find(|e| e.value().name() == "img")
                .expect("counted one");
            let link = img
                .ancestors()
                .filter_map(ElementRef::wrap)
                .take_while(|a| a.id() != fig.id())
                .find(|a| a.value().name() == "a")
                .and_then(|a| a.value().attr("href"))
                .and_then(|h| self.link(h));
            let mut after = Vec::new();
            let caption = caption_el
                .map(|c| self.caption_runs(c, f, &mut after))
                .unwrap_or_default();
            let hint = ImageHint {
                align: align_from_classes(fig).or_else(|| align_from_classes(img)),
                caption,
                link,
                ..ImageHint::default()
            };
            let outcome = self.image(img, hint);
            f.out.extend(outcome.into_blocks());
            f.out.extend(after);
            return;
        }
        // A table, a pull quote, a video, or a plain wrapper: its content, then its
        // caption as a paragraph.
        for child in fig.children() {
            if caption_el.is_some_and(|c| c.id() == child.id()) {
                continue;
            }
            self.block_node(child, f);
        }
        self.flush(f);
        if let Some(cap) = caption_el {
            self.caption_paragraph(cap, f);
        }
    }

    /// A caption on its own: a paragraph (and whatever block content it held).
    pub(crate) fn caption_paragraph(&mut self, cap: ElementRef, f: &mut Flow) {
        let mut after = Vec::new();
        let runs = self.caption_runs(cap, f, &mut after);
        if !runs.is_empty() {
            f.out
                .push(block(BlockKind::Paragraph { runs, align: None }));
        }
        f.out.extend(after);
    }

    /// A gallery written as HTML (an old block-editor gallery, a classic one): one
    /// image per `<img>`, each with the caption and link of its own item.
    pub(crate) fn gallery_from_html(
        &mut self,
        gallery: ElementRef,
        columns: Option<u8>,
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
                .and_then(|a| a.value().attr("href"))
                .and_then(|h| self.link(h));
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
        self.push_gallery(images, columns, f);
        f.out.extend(leftovers);
        let caption = gallery.child_elements().find(|c| {
            c.value().name() == "figcaption"
                && !c.value().has_class("blocks-gallery-item__caption", NO_CASE)
        });
        if let Some(cap) = caption {
            self.caption_paragraph(cap, f);
        }
    }

    /// A gallery block from its images (nothing when there are none).
    pub(crate) fn push_gallery(&mut self, images: Vec<Block>, columns: Option<u8>, f: &mut Flow) {
        if images.is_empty() {
            return;
        }
        let columns = columns.map(|c| c.clamp(1, 8));
        f.out
            .push(block_with(BlockKind::Gallery { columns }, images));
    }

    /// An embed block for a URL. A Kindle Instant Preview card is the `kindle` embed
    /// of its card URL, whichever way it came (a frame, an embed block).
    pub(crate) fn embed(&mut self, provider: &str, url: &str, f: &mut Flow) {
        let url = url.trim();
        let web = url.starts_with("https://") || url.starts_with("http://");
        if let Some(card) = ferropress_core::embed::kindle_card(url) {
            f.out.push(block(BlockKind::Embed {
                provider: ferropress_core::embed::KINDLE_PROVIDER.to_owned(),
                url: card,
            }));
        } else if web && ferropress_core::is_safe_href(url) {
            f.out.push(block(BlockKind::Embed {
                provider: provider.to_owned(),
                url: url.to_owned(),
            }));
        } else {
            self.issue(
                Issue::new(
                    Level::Warning,
                    "element_dropped",
                    "an embed with no usable URL was removed",
                )
                .with_detail(url),
            );
        }
    }

    /// A table, one paragraph per row (cells separated by ` | `, header cells bold).
    pub(crate) fn table(&mut self, table: ElementRef, f: &mut Flow) {
        let mut rows = 0;
        if let Some(caption) = table
            .child_elements()
            .find(|c| c.value().name() == "caption")
        {
            self.caption_paragraph(caption, f);
        }
        // The table's own rows: a table nested in a cell is converted with that cell.
        let trs: Vec<_> = table
            .child_elements()
            .flat_map(|c| match c.value().name() {
                "tr" => vec![c],
                "thead" | "tbody" | "tfoot" => c
                    .child_elements()
                    .filter(|r| r.value().name() == "tr")
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        for tr in trs {
            let mut row = f.nested();
            let mut first = true;
            for cell in tr
                .child_elements()
                .filter(|c| matches!(c.value().name(), "td" | "th"))
            {
                if !first {
                    row.runs.text(&Style::default(), " | ");
                }
                first = false;
                let style = if cell.value().name() == "th" {
                    Style::default().with_mark("bold")
                } else {
                    Style::default()
                };
                self.inline_children(*cell, &style, &mut row);
            }
            self.flush(&mut row);
            if !row.out.is_empty() {
                rows += 1;
            }
            f.out.extend(row.out);
        }
        self.issue(Issue::new(
            Level::Warning,
            "table_flattened",
            format!(
                "a table became {rows} paragraph(s), one per row with cells separated by \" | \" (Ferropress has no table block)"
            ),
        ));
    }

    /// `<iframe>`, `<video>`, `<audio>`, `<object>`, `<embed>`.
    pub(crate) fn media_element(&mut self, el: ElementRef, f: &mut Flow) {
        let name = el.value().name();
        let src = el
            .value()
            .attr("src")
            .or_else(|| el.value().attr("data"))
            .or_else(|| {
                el.child_elements()
                    .find(|c| c.value().name() == "source")
                    .and_then(|s| s.value().attr("src"))
            })
            .unwrap_or_default()
            .trim()
            .to_owned();
        if name == "iframe" && !src.is_empty() {
            let (provider, url) = embeds::from_iframe(&src);
            let message = if provider == ferropress_core::embed::KINDLE_PROVIDER {
                "a Kindle Instant Preview frame became a Kindle card embed (shown as its frame)"
            } else {
                "an inline frame became an embed (shown as a link until a theme renders it)"
            };
            self.issue(Issue::new(Level::Note, "embed_from_iframe", message).with_detail(&src));
            self.embed(&provider, &url, f);
            return;
        }
        self.media_link(name, &src, f);
    }

    /// A link to a video, audio file or document Ferropress media cannot hold.
    pub(crate) fn media_link(&mut self, what: &str, src: &str, f: &mut Flow) {
        if src.is_empty() {
            self.issue(Issue::new(
                Level::Warning,
                "element_dropped",
                format!("removed a <{what}> with no source"),
            ));
            return;
        }
        let href = self.link(src);
        self.issue(
            Issue::new(
                Level::Warning,
                "non_image_media",
                format!(
                    "a {what} became a link to its file (Ferropress media holds images only; host the file and update the link)"
                ),
            )
            .with_detail(src),
        );
        if let Some(href) = href {
            let text = src.rsplit('/').next().unwrap_or(src).to_owned();
            f.out.push(block(BlockKind::Paragraph {
                runs: vec![InlineRun {
                    text,
                    marks: Vec::new(),
                    href: Some(href),
                }],
                align: None,
            }));
        }
    }
}

/// Whether a figure holds pictures and their captions and nothing else: no text
/// outside a caption, no table, quote or media. Only such a figure is an image or a
/// gallery; anything else is walked as content so nothing in it is lost.
fn only_images(fig: ElementRef) -> bool {
    let is_caption = |e: &ElementRef| {
        matches!(e.value().name(), "figcaption" | "dd" | "dt")
            || e.value().has_class("wp-caption-text", NO_CASE)
    };
    for node in fig.descendants() {
        match node.value() {
            scraper::Node::Text(t) if !t.trim().is_empty() => {
                let in_caption = node
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .take_while(|a| a.id() != fig.id())
                    .any(|a| is_caption(&a));
                if !in_caption {
                    return false;
                }
            }
            scraper::Node::Element(e)
                if matches!(
                    e.name(),
                    "table"
                        | "blockquote"
                        | "iframe"
                        | "video"
                        | "audio"
                        | "object"
                        | "embed"
                        | "pre"
                ) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

/// `wp-image-123` → 123.
pub(crate) fn attachment_id_from_classes(el: ElementRef) -> Option<u64> {
    el.value()
        .classes()
        .find_map(|c| c.strip_prefix("wp-image-").and_then(|n| n.parse().ok()))
}

/// `alignleft` / `alignright` / `aligncenter` / `alignwide` / `alignfull`.
pub(crate) fn align_from_classes(el: ElementRef) -> Option<String> {
    el.value().classes().find_map(|c| {
        let a = c.strip_prefix("align")?;
        IMAGE_ALIGNMENTS.contains(&a).then(|| a.to_owned())
    })
}

/// `columns-3` (block editor) or `gallery-columns-3` (classic) → 3.
pub(crate) fn columns_from_classes(el: ElementRef) -> Option<u8> {
    el.value().classes().find_map(|c| {
        c.strip_prefix("gallery-columns-")
            .or_else(|| c.strip_prefix("columns-"))
            .and_then(|n| n.parse().ok())
    })
}

/// An image inside an `<a>` alone, or alone — for a `[caption]`'s content.
pub(crate) fn find_image(root: ElementRef<'_>) -> Option<(ElementRef<'_>, Option<&str>)> {
    for el in root.descendent_elements() {
        match el.value().name() {
            "a" => {
                if let Some(img) = sole_image(el) {
                    return Some((img, el.value().attr("href")));
                }
            }
            "img" => return Some((el, None)),
            _ => {}
        }
    }
    None
}

/// Collect the runs of everything in `root` but the image.
pub(crate) fn text_around_image(
    conv: &mut Converter,
    root: ElementRef,
    f: &Flow,
) -> Vec<InlineRun> {
    let mut cap = f.nested();
    for child in root.children() {
        let skip = ElementRef::wrap(child).is_some_and(|e| {
            e.value().name() == "img" || (e.value().name() == "a" && sole_image(e).is_some())
        });
        if !skip {
            conv.inline_node(child, &Style::default(), &mut cap);
        }
    }
    let mut runs = Runs::default();
    std::mem::swap(&mut runs, &mut cap.runs);
    runs.take()
}
