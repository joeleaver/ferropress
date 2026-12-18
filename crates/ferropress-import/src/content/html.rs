//! HTML → blocks: the walker every body ends in.
//!
//! Block-level elements become blocks (`p`, `h1`–`h6`, lists, `blockquote`,
//! `pre`, `hr`, figures, tables); inline elements become marks and links on the
//! runs of the block they are in; wrappers (`div`, `section`, unknown elements)
//! are looked through. An image, embed or other block-level thing met inside a
//! paragraph splits the paragraph around it, as WordPress's own editor does.
//!
//! In [`Mode::Autop`] (classic content) the text follows `wpautop`: a blank line
//! ends a paragraph and a single newline is a line break. In [`Mode::Html`]
//! (block-editor HTML) newlines are only formatting, as in a browser.
//!
//! Figures, images, tables and media elements are in [`super::figures`]; lists,
//! quotes and preformatted text in [`super::structure`].

use ego_tree::NodeRef;
use scraper::{ElementRef, Node};

use ferropress_core::{BlockKind, media_url};

use super::embeds;
use super::font_size::worn::{Size, Text};
use super::inline::{Runs, Style};
use super::shortcodes::{SHORTCODE_TAG, Shortcode};
use super::{Converter, block};
use crate::report::{Issue, Level};
use crate::urls::LinkTarget;

/// How text newlines are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// As a browser does: all whitespace is a space.
    Html,
    /// As `wpautop` does: a blank line ends a paragraph, a newline is a line break.
    Autop,
}

/// The kind of block the collected runs become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    Paragraph,
    Heading(u8),
    Quote,
}

/// Where a walk puts what it finds.
pub(crate) struct Flow<'s> {
    pub(crate) out: Vec<ferropress_core::Block>,
    pub(crate) runs: Runs,
    pub(crate) kind: TextKind,
    /// The alignment the text in hand is under ([`super::text_align`]), which a
    /// paragraph or heading made from it keeps.
    pub(crate) align: Option<&'static str>,
    /// The theme's font size the text in hand is under ([`super::font_size`]), which a
    /// paragraph or heading made from it keeps.
    pub(crate) size: Option<Size>,
    pub(crate) mode: Mode,
    /// Inside `<pre>`: text is shown as written.
    pub(crate) pre: bool,
    pub(crate) codes: &'s [Shortcode],
}

impl<'s> Flow<'s> {
    pub(crate) fn new(mode: Mode, codes: &'s [Shortcode]) -> Self {
        Flow {
            out: Vec::new(),
            runs: Runs::default(),
            kind: TextKind::Paragraph,
            align: None,
            size: None,
            mode,
            pre: false,
            codes,
        }
    }

    /// A fresh flow for a nested part (a list item, a caption), with this one's
    /// mode, shortcodes, alignment and size (which its text inherits).
    pub(crate) fn nested(&self) -> Flow<'s> {
        let mut f = Flow::new(self.mode, self.codes);
        f.align = self.align;
        f.size = self.size.clone();
        f
    }
}

/// What a block's attributes say of its text, for the markup it saved.
#[derive(Default)]
pub(crate) struct Look {
    /// The alignment, where the markup says nothing else.
    pub(crate) align: Option<&'static str>,
    /// The font size ([`Converter::block_size`]), where the markup says nothing else.
    pub(crate) size: Option<Size>,
}

/// Elements whose content never reaches the page as text.
pub(super) const DROPPED: [&str; 18] = [
    "script", "style", "noscript", "template", "form", "input", "button", "select", "textarea",
    "canvas", "svg", "math", "link", "meta", "base", "head", "title", "map",
];

/// Elements that are blocks of their own wherever they appear: inside a paragraph
/// they split it.
const BREAKOUT: [&str; 21] = [
    "img",
    "iframe",
    "video",
    "audio",
    "object",
    "embed",
    "figure",
    "table",
    "ul",
    "ol",
    "pre",
    "hr",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "dl",
    "details",
];

/// Containers that, met inside running text, only start a new line.
const LINE_CONTAINERS: [&str; 17] = [
    "p",
    "div",
    "section",
    "article",
    "li",
    "dd",
    "dt",
    "header",
    "footer",
    "aside",
    "main",
    "nav",
    "address",
    "center",
    "caption",
    "summary",
    "figcaption",
];

impl Converter<'_, '_> {
    /// Convert an HTML fragment.
    pub(crate) fn html_blocks(
        &mut self,
        html: &str,
        mode: Mode,
        codes: &[Shortcode],
    ) -> Vec<ferropress_core::Block> {
        self.html_blocks_looking(html, mode, codes, Look::default())
    }

    /// [`Self::html_blocks`], its text under `look`, what the attributes of the block it
    /// came from say.
    pub(crate) fn html_blocks_looking(
        &mut self,
        html: &str,
        mode: Mode,
        codes: &[Shortcode],
        look: Look,
    ) -> Vec<ferropress_core::Block> {
        let mut flow = Flow::new(mode, codes);
        flow.align = look.align;
        flow.size = look.size;
        self.read_html(html, |conv, doc| {
            conv.block_children(*doc.root_element(), &mut flow);
            conv.flush(&mut flow);
            flow.out
        })
        .unwrap_or_else(|text| text)
    }

    /// Turn the collected runs into a block of the flow's kind.
    pub(crate) fn flush(&mut self, f: &mut Flow) {
        let text = f.take_text();
        if text.is_empty() {
            return;
        }
        let align = f.align.map(str::to_owned);
        let kind = match f.kind {
            TextKind::Heading(level) => {
                let (runs, font_size) = self.wear(text);
                BlockKind::Heading {
                    level,
                    runs,
                    align,
                    font_size,
                }
            }
            TextKind::Quote => BlockKind::Quote {
                runs: self.bare(text),
            },
            TextKind::Paragraph => match autoembed(f.mode, &text) {
                Some(provider) => BlockKind::Embed {
                    provider,
                    url: self.not_words(text).remove(0).text,
                },
                None => {
                    let (runs, font_size) = self.wear(text);
                    BlockKind::Paragraph {
                        runs,
                        align,
                        font_size,
                    }
                }
            },
        };
        f.out.push(block(kind));
    }

    pub(crate) fn block_children(&mut self, node: NodeRef<Node>, f: &mut Flow) {
        for child in node.children() {
            self.block_node(child, f);
        }
    }

    /// A node met at block level. Every element the walk enters, at block level or
    /// inline, counts one level against [`super::MAX_NESTING`]; past that, an
    /// element's text is kept as plain text ([`Self::flat_text`]).
    pub(crate) fn block_node(&mut self, node: NodeRef<Node>, f: &mut Flow) {
        if node.value().is_element() {
            if !self.enter() {
                self.flat_text(node, &Style::default(), f);
                return;
            }
            let outer = self.align_in(node, f);
            let size = self.size_in(node, f);
            self.block_element(node, f);
            self.size_out(size, f);
            self.align_out(outer, f);
            self.leave();
        } else {
            self.block_element(node, f);
        }
    }

    fn block_element(&mut self, node: NodeRef<Node>, f: &mut Flow) {
        let Some(el) = ElementRef::wrap(node) else {
            match node.value() {
                Node::Text(_) => self.inline_node(node, &Style::default(), f),
                Node::Comment(c) => self.comment(c, f),
                _ => {}
            }
            return;
        };
        let name = el.value().name();
        match name {
            "p" => {
                self.flush(f);
                self.inline_children(node, &Style::default(), f);
                self.flush(f);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(f);
                let level = name[1..].parse().unwrap_or(2);
                let outer = std::mem::replace(&mut f.kind, TextKind::Heading(level));
                self.inline_children(node, &Style::default(), f);
                self.flush(f);
                f.kind = outer;
            }
            "ul" | "ol" => {
                self.flush(f);
                let list = self.list(el, f);
                f.out.extend(list);
            }
            "blockquote" => {
                self.flush(f);
                self.quote(el, f);
            }
            "pre" => {
                self.flush(f);
                self.pre(el, f);
            }
            "hr" => {
                self.flush(f);
                f.out.push(block(BlockKind::Separator {}));
            }
            "figure" => {
                self.flush(f);
                self.figure(el, f);
            }
            "img" if self.tracking_pixel(el) => self.drop_tracking_pixel(el),
            "img" => {
                self.flush(f);
                self.loose_image(el, None, f);
            }
            "table" => {
                self.flush(f);
                self.table(el, f);
            }
            "iframe" | "video" | "audio" | "object" | "embed" => {
                self.flush(f);
                self.media_element(el, f);
            }
            "dl" => {
                self.flush(f);
                self.definition_list(el, f);
            }
            "details" => {
                self.flush(f);
                self.details(el, f);
            }
            "br" => {
                if f.runs.has_text() {
                    f.runs.line_break(&Style::default());
                }
            }
            n if n == SHORTCODE_TAG => {
                self.flush(f);
                self.shortcode_element(el, f);
            }
            n if DROPPED.contains(&n) => self.dropped(el),
            n if is_inline(n) => self.inline_node(node, &Style::default(), f),
            // Kept to one call: this walk recurses once per level of nesting, and
            // its frame is what bounds how deep it can go (`bound`).
            _ if self.buttons_markup(el, f) => {}
            _ => {
                // A wrapper (`div`, `section`, an unknown element): its content, as
                // blocks of their own.
                self.flush(f);
                self.block_children(node, f);
                self.flush(f);
            }
        }
    }

    /// `<!--more-->` and `<!--nextpage-->` are WordPress's; other comments are not
    /// content.
    fn comment(&mut self, comment: &str, f: &mut Flow) {
        if self.wp_comment(comment) {
            self.flush(f);
        }
    }

    /// Report a comment WordPress gives a meaning to; `true` for a page break
    /// (which ends the paragraph).
    pub(crate) fn wp_comment(&mut self, comment: &str) -> bool {
        // As WordPress matches them: `<!--more-->` (optionally `<!--more text-->`)
        // and `<!--nextpage-->`, with nothing before the word.
        let word = comment;
        if word.starts_with("more") {
            self.issue(Issue::new(
                Level::Note,
                "more_tag",
                "the \"more\" break is not carried over (an excerpt does its job in Ferropress)",
            ));
        } else if word.starts_with("nextpage") {
            self.issue(Issue::new(
                Level::Warning,
                "page_break_dropped",
                "a page break (<!--nextpage-->) was removed; the pages are now one",
            ));
            return true;
        }
        false
    }

    pub(crate) fn inline_children(&mut self, node: NodeRef<Node>, style: &Style, f: &mut Flow) {
        for child in node.children() {
            self.inline_node(child, style, f);
        }
    }

    /// A node inside running text.
    pub(crate) fn inline_node(&mut self, node: NodeRef<Node>, style: &Style, f: &mut Flow) {
        if node.value().is_element() {
            if !self.enter() {
                self.flat_text(node, style, f);
                return;
            }
            self.inline_element(node, style, f);
            self.leave();
        } else {
            self.inline_element(node, style, f);
        }
    }

    fn inline_element(&mut self, node: NodeRef<Node>, style: &Style, f: &mut Flow) {
        let Some(el) = ElementRef::wrap(node) else {
            match node.value() {
                Node::Text(t) => self.text(node, t, style, f),
                Node::Comment(c) => self.comment(c, f),
                _ => {}
            }
            return;
        };
        let name = el.value().name();
        match name {
            "br" => f.runs.line_break(style),
            "strong" | "b" => self.inline_children(node, &style.with_mark("bold"), f),
            "em" | "i" | "cite" | "dfn" | "var" => {
                self.inline_children(node, &style.with_mark("italic"), f);
            }
            "u" | "ins" => self.inline_children(node, &style.with_mark("underline"), f),
            "s" | "strike" | "del" => {
                self.inline_children(node, &style.with_mark("strikethrough"), f);
            }
            "code" | "kbd" | "tt" | "samp" => {
                self.inline_children(node, &style.with_mark("code"), f);
            }
            "q" => {
                f.runs.text(style, "\u{201c}");
                self.inline_children(node, style, f);
                f.runs.text(style, "\u{201d}");
            }
            "a" => {
                let href = el.value().attr("href").and_then(|h| self.link(h));
                if let Some(img) = sole_image(el) {
                    if self.tracking_pixel(img) {
                        // A link around nothing but a tracking pixel shows nothing.
                        self.drop_tracking_pixel(img);
                    } else {
                        self.flush(f);
                        if href.is_some() {
                            self.image_link_attributes(el);
                        }
                        self.loose_image(img, href, f);
                    }
                } else {
                    let new_window = href.is_some() && self.opens_new_window(el);
                    self.inline_children(node, &style.with_link(href, new_window), f);
                }
            }
            // Left out of the running text, which stays one paragraph around it.
            "img" if self.tracking_pixel(el) => self.drop_tracking_pixel(el),
            n if n == SHORTCODE_TAG || BREAKOUT.contains(&n) => {
                // A block inside running text splits the text around it.
                self.flush(f);
                self.block_node(node, f);
            }
            n if DROPPED.contains(&n) => self.dropped(el),
            n if LINE_CONTAINERS.contains(&n) => {
                f.runs.separate(style);
                self.inline_children(node, style, f);
                f.runs.separate(style);
            }
            _ => self.inline_children(node, style, f),
        }
    }

    /// The text of an element nested past [`super::MAX_NESTING`], in `style`, as
    /// lines of the flow: its markup is not followed (the walk would recurse as
    /// deep as the markup goes), but none of its text is lost. Elements whose
    /// content never shows are still left out, and reported.
    pub(crate) fn flat_text(&mut self, node: NodeRef<Node>, style: &Style, f: &mut Flow) {
        enum Step<'a> {
            Visit(NodeRef<'a, Node>),
            EndBlock,
        }
        let mut steps = vec![Step::Visit(node)];
        while let Some(step) = steps.pop() {
            let node = match step {
                Step::Visit(node) => node,
                Step::EndBlock => {
                    f.runs.separate(style);
                    continue;
                }
            };
            match node.value() {
                Node::Text(t) => self.text(node, t, style, f),
                Node::Element(e) => {
                    let name = e.name();
                    if DROPPED.contains(&name) {
                        if let Some(el) = ElementRef::wrap(node) {
                            self.dropped(el);
                        }
                        continue;
                    }
                    if name == "br" {
                        f.runs.line_break(style);
                        continue;
                    }
                    if LINE_CONTAINERS.contains(&name) || BREAKOUT.contains(&name) {
                        f.runs.separate(style);
                        steps.push(Step::EndBlock);
                    }
                    steps.extend(node.children().rev().map(Step::Visit));
                }
                _ => {}
            }
        }
    }

    /// A text node, by the flow's rules, in the colour it keeps.
    fn text(&mut self, node: NodeRef<Node>, text: &str, style: &Style, f: &mut Flow) {
        let colored;
        let style = match self.colors.of(node) {
            Some(color) => {
                colored = style.with_color(Some(color.clone()));
                &colored
            }
            None => style,
        };
        let node = node.id();
        if f.pre {
            f.runs.at_node(node);
            f.runs.preformatted(style, text);
            return;
        }
        if f.mode == Mode::Html {
            f.runs.at_node(node);
            f.runs.text(style, text);
            return;
        }
        // wpautop: count the newlines between pieces of text; two or more (a blank
        // line) end the paragraph, one is a line break.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if !text.contains('\n') {
            // No line in it: plain text, a space between two inline elements
            // included (`<a>link</a> <b>bold</b>`).
            f.runs.at_node(node);
            f.runs.text(style, &text);
            return;
        }
        let mut newlines = 0;
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                newlines += 1;
            }
            if line.trim_matches([' ', '\t', '\x0c']).is_empty() {
                continue;
            }
            self.autop_break(newlines, style, f);
            newlines = 0;
            f.runs.at_node(node);
            f.runs.text(style, line);
        }
        self.autop_break(newlines, style, f);
    }

    fn autop_break(&mut self, newlines: usize, style: &Style, f: &mut Flow) {
        match newlines {
            0 => {}
            1 => f.runs.line_break(style),
            _ if f.kind == TextKind::Paragraph => self.flush(f),
            _ => f.runs.separate(style),
        }
    }

    /// Report an element whose content does not reach Ferropress.
    pub(crate) fn dropped(&mut self, el: ElementRef) {
        let name = el.value().name();
        if name == "form" {
            return self.form_element(el);
        }
        let why = match name {
            "input" | "button" | "select" | "textarea" => {
                "Ferropress content has no forms".to_owned()
            }
            "script" | "noscript" | "style" | "template" => {
                "post content runs no scripts or styles".to_owned()
            }
            _ => format!("Ferropress has no block for <{name}>"),
        };
        self.issue(
            Issue::new(
                Level::Warning,
                "element_dropped",
                format!("removed a <{name}>: {why}"),
            )
            .with_detail(el.html()),
        );
    }

    /// Rewrite a link to the old site to the new one. `None`: no usable link
    /// (empty, or a scheme that is never a link).
    pub(crate) fn link(&mut self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() {
            return None;
        }
        let fragment = href.find('#').map(|i| &href[i..]).unwrap_or("");
        let rewritten = match self.ctx.urls.classify(href) {
            None => href.to_owned(),
            Some(target) => {
                self.used(&target);
                match self.target_url(&target) {
                    Some(url) if matches!(target, LinkTarget::Item(_)) => {
                        format!("{url}{fragment}")
                    }
                    Some(url) => url,
                    None => {
                        self.unresolved(&target, href);
                        href.to_owned()
                    }
                }
            }
        };
        if ferropress_core::is_safe_href(&rewritten) {
            Some(rewritten)
        } else {
            self.issue(
                Issue::new(
                    Level::Warning,
                    "unsafe_link_dropped",
                    "a link with a scheme Ferropress never links to was removed (its text is kept)",
                )
                .with_detail(href),
            );
            None
        }
    }

    /// Where an old-site target lives now.
    pub(crate) fn target_url(&self, target: &LinkTarget) -> Option<String> {
        let resolve = self.ctx.resolve;
        match target {
            LinkTarget::Item(id) if self.ctx.attachments.contains_key(id) => {
                resolve.media(*id).map(|t| media_url(&t))
            }
            LinkTarget::Item(id) => resolve.item_path(*id),
            LinkTarget::Media { attachment, .. } => {
                resolve.media(*attachment).map(|t| media_url(&t))
            }
            LinkTarget::Upload { file } => resolve.upload(file).map(|t| media_url(&t)),
        }
    }

    /// Report a link to the old site that has no new address.
    pub(crate) fn unresolved(&mut self, target: &LinkTarget, href: &str) {
        let (level, code, message) = match target {
            LinkTarget::Item(_) => (
                Level::Note,
                "link_not_rewritten",
                "a link to something on the old site that is not imported was left pointing there",
            ),
            _ => (
                Level::Warning,
                "media_unresolved",
                "a link to an uploaded file that was not imported was left pointing at the old site",
            ),
        };
        self.issue(Issue::new(level, code, message).with_detail(href));
    }
}

/// The provider of the embed WordPress makes of a URL alone on its line (classic content
/// only; the block editor writes an embed block).
fn autoembed(mode: Mode, text: &Text) -> Option<String> {
    match text.runs() {
        [only] if mode == Mode::Autop && only.marks.is_empty() && only.href.is_none() => {
            embeds::autoembed_provider(&only.text)
        }
        _ => None,
    }
}

/// Whether an element is inline (its text flows in the surrounding block).
pub(super) fn is_inline(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "cite"
            | "code"
            | "data"
            | "del"
            | "dfn"
            | "em"
            | "font"
            | "i"
            | "ins"
            | "kbd"
            | "label"
            | "mark"
            | "q"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strike"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "tt"
            | "u"
            | "var"
            | "wbr"
    )
}

/// The `<img>` an `<a>` holds and nothing else (whitespace aside).
pub(crate) fn sole_image(a: ElementRef<'_>) -> Option<ElementRef<'_>> {
    let mut img = None;
    for child in a.children() {
        match child.value() {
            Node::Text(t) if t.trim().is_empty() => {}
            Node::Element(e) if e.name() == "img" && img.is_none() => img = ElementRef::wrap(child),
            Node::Comment(_) => {}
            _ => return None,
        }
    }
    img
}
