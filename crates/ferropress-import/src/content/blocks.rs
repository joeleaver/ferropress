//! Block-editor blocks → Ferropress blocks.
//!
//! Most core blocks save complete HTML, so they go through the HTML walker
//! ([`super::html`]); what is decided here is what the HTML does not say (an
//! image's attachment id and width, a gallery's columns, an embed's URL), the
//! blocks with no HTML at all (dynamic blocks, reusable-block references,
//! footnotes), and the layout containers, whose pieces are walked one by one so
//! the blocks inside keep their attributes (columns, rows and spacers become
//! Ferropress layouts: [`super::layout`]; a picture beside text too:
//! [`super::media_text`]; a group of buttons, buttons: [`super::buttons`]).

use ferropress_core::{Block, BlockKind};
use scraper::{ElementRef, Html};
use serde_json::Value;

use super::figures::{ImageHint, ImageOutcome};
use super::galleries::columns_from_classes;
use super::gutenberg::{GBlock, Inner};
use super::html::{Flow, Look, Mode};
use super::inline::Style;
use super::parse::Parsed;
use super::{Converter, block_with, embeds, text_align};
use crate::report::{Issue, Level};

/// Blocks whose saved HTML is a complete rendering of what they hold.
const HTML_BLOCKS: [&str; 17] = [
    "core/paragraph",
    "core/heading",
    "core/list",
    "core/list-item",
    "core/quote",
    "core/pullquote",
    "core/code",
    "core/preformatted",
    "core/verse",
    "core/separator",
    "core/table",
    "core/details",
    "core/button",
    "core/missing",
    "core/text-columns",
    "core/subhead",
    "core/file",
];

/// Layout blocks Ferropress has no layout for: their content is kept, their
/// arrangement is not. (A group is a row when its layout is horizontal flex,
/// [`is_row`]; a column outside a columns block has no layout to sit in.)
const CONTAINERS: [&str; 4] = ["core/group", "core/column", "core/cover", "core/row"];

impl Converter<'_, '_> {
    /// Map one block (and what it holds) onto `out`.
    pub(crate) fn map_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        self.under_block(b, |conv| conv.map_kind(b, out));
    }

    /// [`Self::map_block`], by what kind of block it is.
    fn map_kind(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let name = b.name.as_str();
        if let Some(plugin) = crate::forms::block_plugin(name) {
            // The form and its field blocks: one finding, nothing imported.
            return self.form_block(b, &plugin);
        }
        match name {
            // Divi wraps its builder's shortcodes in a placeholder block when the block
            // editor is on.
            "core/freeform" | "core/shortcode" | "divi/placeholder" => {
                let html = self.html_of(b);
                out.extend(self.classic(&html))
            }
            "core/html" => {
                self.issue(Issue::new(
                    Level::Note,
                    "custom_html_converted",
                    "a Custom HTML block was converted to blocks (Ferropress content holds no raw HTML)",
                ));
                let html = self.html_of(b);
                self.html_into(&html, out);
            }
            "core/paragraph" | "core/heading" => {
                let look = Look {
                    align: text_align::of_block(b),
                    size: self.block_size(b),
                };
                let html = self.html_of(b);
                self.html_into_looking(&html, look, out);
            }
            n if HTML_BLOCKS.contains(&n) => self.whole_block(b, out),
            "core/image" => out.extend(self.image_block(b)),
            "core/gallery" => self.gallery_block(b, out),
            "core/embed" => self.embed_block(b, out),
            n if n.starts_with("core-embed/") => self.embed_block(b, out),
            "core/video" | "core/audio" => {
                let html = self.html_of(b);
                let read = self.read_html(&html, |conv, doc| conv.media_block(b, doc));
                out.extend(read.unwrap_or_else(|text| text));
            }
            "core/more" => self.more_block(b, out),
            "core/nextpage" => self.issue(Issue::new(
                Level::Warning,
                "page_break_dropped",
                "a page break was removed; the pages are now one",
            )),
            "core/spacer" => out.extend(self.spacer_block(b)),
            "core/buttons" => self.buttons_block(b, out),
            "core/columns" => self.under_container(b, |conv| conv.columns_block(b, out)),
            "core/media-text" => self.under_container(b, |conv| conv.media_text_block(b, out)),
            "core/group" | "core/row" if is_row(b) => {
                self.under_container(b, |conv| conv.row_block(b, out));
            }
            "core/group" if self.styled_group(b, out) => {}
            "core/block" => {
                let id = b.attr_u64("ref").unwrap_or(0);
                if !self.reusable(id, out) {
                    self.unsupported(
                        b,
                        "it shows a reusable block that is not in the export (or nests too deep)",
                    );
                }
            }
            "core/footnotes" => self.footnotes(b, out),
            super::lightbox::BLOCK => self.lightbox_block(b, out),
            n if CONTAINERS.contains(&n) => {
                self.issue(
                    Issue::new(
                        Level::Note,
                        "layout_flattened",
                        format!(
                            "a {} block's layout was not kept; its content follows in order",
                            n.trim_start_matches("core/")
                        ),
                    )
                    .with_detail(b.opener()),
                );
                // Its look goes with its layout: nothing is left to wear it.
                self.look_not_kept(b, "layout");
                self.walk_pieces(b, out);
            }
            _ => self.other_block(b, out),
        }
    }

    /// A block-editor HTML fragment.
    pub(super) fn html_into(&mut self, html: &str, out: &mut Vec<Block>) {
        self.html_into_looking(html, Look::default(), out);
    }

    /// [`Self::html_into`], its text under `look` (from the block's attributes).
    fn html_into_looking(&mut self, html: &str, look: Look, out: &mut Vec<Block>) {
        let (html, codes) = self.expand_shortcodes(html);
        out.extend(self.html_blocks_looking(&html, Mode::Html, &codes, look));
    }

    /// A block converted from all the HTML it saved, its text under the block's font size.
    fn whole_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let look = Look {
            align: None,
            size: self.block_size(b),
        };
        let html = self.html_of(b);
        self.html_into_looking(&html, look, out);
    }

    /// The HTML `b` saved, to convert the block from, with the *Link* colours it doesn't have
    /// ([`GBlock::html_with_link_colors`]): the sizes of the blocks inside it that the HTML
    /// doesn't have are reported.
    pub(super) fn html_of(&mut self, b: &GBlock) -> String {
        self.sizes_inside(b);
        b.html_with_link_colors()
    }

    /// A container's pieces in order: its own HTML (a cover's background image) and its
    /// inner blocks. Its own colours and font are lost ([`Self::under_container`]).
    pub(super) fn walk_pieces(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        self.under_container(b, |conv| {
            for piece in &b.inner {
                match piece {
                    Inner::Block(inner) => conv.map_block(inner, out),
                    Inner::Html(_) => conv.walk_html(piece, out),
                }
            }
        });
    }

    /// A container's own HTML between its inner blocks.
    pub(super) fn walk_html(&mut self, piece: &Inner, out: &mut Vec<Block>) {
        if let Inner::Html(h) = piece
            && !h.trim().is_empty()
        {
            self.html_into(h, out);
        }
    }

    /// A block the importer has no mapping for.
    fn other_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let html = b.html();
        if html.trim().is_empty() {
            self.unsupported(
                b,
                "it is drawn by its plugin or theme when the page is shown, and the export holds only its settings",
            );
            return;
        }
        self.issue(
            Issue::new(
                Level::Warning,
                "block_from_html",
                format!(
                    "the {} block has no Ferropress counterpart; it was converted from the HTML it saved",
                    b.name
                ),
            )
            .with_detail(b.opener()),
        );
        self.whole_block(b, out);
    }

    /// Report a block that left nothing behind.
    pub(super) fn unsupported(&mut self, b: &GBlock, why: &str) {
        self.issue(
            Issue::new(
                Level::Warning,
                "block_unsupported",
                format!("the {} block was not imported: {why}", b.name),
            )
            .with_detail(b.opener()),
        );
    }

    /// `core/image`: the picture, its caption and link from the HTML; its
    /// attachment, alignment and width from the attributes.
    fn image_block(&mut self, b: &GBlock) -> Vec<Block> {
        let html = self.html_of(b);
        self.read_html(&html, |conv, doc| conv.image_in(b, doc))
            .unwrap_or_else(|text| {
                self.look_not_kept(b, "image");
                text
            })
    }

    /// [`Self::image_block`], its HTML parsed.
    fn image_in(&mut self, b: &GBlock, doc: &Html) -> Vec<Block> {
        let root = doc.root_element();
        let Some(img) = root
            .descendent_elements()
            .find(|e| e.value().name() == "img")
        else {
            // An image block with no picture yet (left empty in the editor).
            if b.attr_u64("id").is_some() || b.attr_str("url").is_some() {
                self.unsupported(b, "it has no <img> in its saved HTML");
            }
            self.look_not_kept(b, "image");
            return Vec::new();
        };
        let f = self.block_flow(b);
        let mut after = Vec::new();
        let link = img
            .ancestors()
            .filter_map(ElementRef::wrap)
            .find(|a| a.value().name() == "a")
            .and_then(|a| self.image_link(a));
        let caption = root
            .descendent_elements()
            .find(|e| e.value().name() == "figcaption")
            .map(|c| self.caption_runs(c, &f, &mut after))
            .unwrap_or_default();
        let hint = ImageHint {
            id: b.attr_u64("id"),
            align: b
                .attr_str("align")
                .filter(|a| *a != "none")
                .map(str::to_owned)
                .or_else(|| {
                    super::figures::align_from_classes(
                        root.descendent_elements()
                            .find(|e| e.value().name() == "figure")?,
                    )
                }),
            width: block_width(b.attrs.get("width")),
            caption,
            // WordPress enlarges only a picture that links nowhere; `image` keeps a link
            // over it the same way.
            enlarge: b.lightbox_enabled(),
            link,
        };
        // The picture wears the image's style (here, and in a gallery); it comes
        // first, before what its caption couldn't hold.
        let mut out = match self.image(img, hint) {
            ImageOutcome::Image(mut picture) => {
                picture.style = self.block_style(b, "image");
                vec![picture]
            }
            ImageOutcome::Fallback(blocks) => {
                self.look_not_kept(b, "image");
                blocks
            }
        };
        out.extend(after);
        out
    }

    /// `core/gallery`: since WordPress 5.9 a gallery holds image blocks; before, it
    /// was one block with the images in its HTML. The gallery wears the block's style;
    /// its caption, and anything in it that is not an image, follow it.
    fn gallery_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let columns = b
            .attr_u64("columns")
            .and_then(|c| u8::try_from(c).ok())
            .filter(|c| *c > 0);
        if let Parsed::Text(text) = self.parse_html(&b.html()) {
            self.sizes_inside(b);
            self.look_not_kept(b, "gallery");
            return out.extend(text);
        }
        // Its image blocks are converted each from its own HTML, not from here.
        let own: String = b
            .inner
            .iter()
            .filter_map(|piece| match piece {
                Inner::Html(html) => Some(html.as_str()),
                Inner::Block(_) => None,
            })
            .collect();
        let read = self.read_html(&own, |conv, doc| conv.gallery_in(b, columns, doc));
        out.extend(read.unwrap_or_else(|text| text));
    }

    /// [`Self::gallery_block`], the HTML that is the gallery's own parsed.
    fn gallery_in(&mut self, b: &GBlock, columns: Option<u8>, doc: &Html) -> Vec<Block> {
        let gallery = doc
            .root_element()
            .descendent_elements()
            .find(|e| e.value().name() == "figure" || e.value().name() == "ul");
        let mut f = self.block_flow(b);
        if b.blocks().next().is_none() {
            match gallery {
                Some(g) => {
                    let columns = columns.or_else(|| columns_from_classes(g));
                    self.gallery_from_html(g, columns, Some(b), &mut f);
                }
                None => {
                    self.unsupported(b, "it holds no images");
                    self.look_not_kept(b, "gallery");
                }
            }
            return f.out;
        }
        let mut images = Vec::new();
        let mut rest = Vec::new();
        for inner in b.blocks() {
            if inner.name == "core/image" {
                for got in self.under_block(inner, |conv| conv.image_block(inner)) {
                    if matches!(got.kind, BlockKind::Image { .. }) {
                        images.push(got);
                    } else {
                        rest.push(got);
                    }
                }
            } else {
                self.map_block(inner, &mut rest);
            }
        }
        let columns = columns
            .or_else(|| gallery.and_then(columns_from_classes))
            // The editor's default: as many as there are images, up to three.
            .or_else(|| u8::try_from(images.len().clamp(1, 3)).ok());
        self.push_gallery(images, columns, Some(b), &mut f);
        f.out.extend(rest);
        if let Some(g) = gallery {
            let caption = g
                .child_elements()
                .find(|c| c.value().name() == "figcaption");
            if let Some(cap) = caption {
                self.caption_paragraph(cap, &mut f);
            }
        }
        f.out
    }

    /// `core/embed` (and the older `core-embed/youtube` and so on).
    fn embed_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let html = self.html_of(b);
        let read = self.read_html(&html, |conv, doc| conv.embed_in(b, doc));
        out.extend(read.unwrap_or_else(|text| text));
    }

    /// [`Self::embed_block`], its HTML parsed.
    fn embed_in(&mut self, b: &GBlock, doc: &Html) -> Vec<Block> {
        let wrapper = doc.root_element().descendent_elements().find(|e| {
            e.value().has_class(
                "wp-block-embed__wrapper",
                scraper::CaseSensitivity::AsciiCaseInsensitive,
            )
        });
        if let Some(wrapper) = wrapper {
            self.not_words_in(wrapper);
        }
        let url = b
            .attr_str("url")
            .map(str::to_owned)
            .or_else(|| wrapper.map(|w| w.text().collect::<String>().trim().to_owned()));
        let mut f = self.block_flow(b);
        match url.filter(|u| !u.is_empty()) {
            Some(url) => {
                let provider = b
                    .attr_str("providerNameSlug")
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .or_else(|| b.name.strip_prefix("core-embed/").map(str::to_owned))
                    .unwrap_or_else(|| embeds::provider_from_url(&url));
                self.embed(&provider, &url, &mut f);
            }
            None => self.unsupported(b, "it has no URL"),
        }
        self.caption_after(doc, &mut f);
        f.out
    }

    /// `core/video` and `core/audio`, the block's HTML parsed: a link to the file, then
    /// the caption.
    fn media_block(&mut self, b: &GBlock, doc: &Html) -> Vec<Block> {
        let mut f = self.block_flow(b);
        match doc
            .root_element()
            .descendent_elements()
            .find(|e| matches!(e.value().name(), "video" | "audio"))
        {
            Some(el) => self.media_element(el, &mut f),
            None => self.unsupported(b, "it holds no media source"),
        }
        self.caption_after(doc, &mut f);
        f.out
    }

    /// A flow for the text `b` saved, under the block's font size.
    fn block_flow(&self, b: &GBlock) -> Flow<'static> {
        let mut f = Flow::new(Mode::Html, &[]);
        f.size = self.block_size(b);
        f
    }

    /// A figure's caption, as a paragraph after what the figure became.
    fn caption_after(&mut self, doc: &Html, f: &mut Flow) {
        let caption = doc
            .root_element()
            .descendent_elements()
            .find(|e| e.value().name() == "figcaption");
        if let Some(cap) = caption {
            self.caption_paragraph(cap, f);
        }
    }

    /// `core/footnotes`: the post's `footnotes` meta, as a numbered list. Its links keep the
    /// block's *Link* colour; its text colour and font are lost.
    fn footnotes(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let notes: Vec<Value> = self
            .ctx
            .footnotes
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        let items = self.under_own_link_color(b, |conv| {
            let mut items = Vec::new();
            for note in &notes {
                let content = note.get("content").and_then(Value::as_str);
                items.extend(conv.footnote(b, content.unwrap_or_default()));
            }
            items
        });
        if items.is_empty() {
            if self
                .ctx
                .footnotes
                .is_some_and(|f| !f.trim().is_empty() && f.trim() != "[]")
            {
                self.issue(Issue::new(
                    Level::Warning,
                    "footnotes_unreadable",
                    "the post's footnotes could not be read and were not imported",
                ));
            }
            return;
        }
        self.container_text_look(b);
        self.issue(Issue::new(
            Level::Note,
            "footnotes_as_list",
            "footnotes became a numbered list at the end of the post",
        ));
        out.push(block_with(BlockKind::List { ordered: true }, items));
    }

    /// One note of the footnotes block `b`.
    fn footnote(&mut self, b: &GBlock, content: &str) -> Vec<Block> {
        let mut f = self.block_flow(b);
        self.read_html(content, |conv, doc| {
            let logged = conv.logged();
            conv.inline_children(*doc.root_element(), &Style::default(), &mut f);
            // Only the words after the last block among them are the note.
            conv.discarded_since(logged);
            let text = f.take_text();
            if text.is_empty() {
                Vec::new()
            } else {
                vec![conv.paragraph(text)]
            }
        })
        .unwrap_or_else(|text| text)
    }
}

/// Whether a group block is a row: its layout is flex and not vertical (a vertical
/// flex group is a stack, which is just blocks one after another). `core/row` is
/// the same block under the name some editors gave it.
fn is_row(b: &GBlock) -> bool {
    let layout = b.attrs.get("layout");
    let get = |key: &str| layout.and_then(|l| l.get(key)).and_then(Value::as_str);
    match b.name.as_str() {
        "core/row" => get("orientation") != Some("vertical"),
        _ => get("type") == Some("flex") && get("orientation") != Some("vertical"),
    }
}

/// An image block's `width` attribute: a number of pixels, or `"300px"`.
/// Percentages and other units are not pixel widths.
fn block_width(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Number(n) => n.as_f64().filter(|w| *w >= 1.0).map(|w| w.round() as u32),
        Value::String(s) => s
            .trim()
            .strip_suffix("px")
            .unwrap_or(s.trim())
            .parse::<f64>()
            .ok()
            .map(|w| w.round() as u32),
        _ => None,
    }
}
