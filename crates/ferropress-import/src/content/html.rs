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
//! Figures, images, tables and media elements are in [`super::figures`].

use ego_tree::NodeRef;
use scraper::{ElementRef, Html, Node};

use ferropress_core::{BlockKind, media_url};

use super::embeds;
use super::inline::{Runs, Style};
use super::shortcodes::{SHORTCODE_TAG, Shortcode};
use super::{Converter, block, block_with};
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
            mode,
            pre: false,
            codes,
        }
    }

    /// A fresh flow for a nested part (a list item, a caption), with this one's
    /// mode and shortcodes.
    pub(crate) fn nested(&self) -> Flow<'s> {
        Flow::new(self.mode, self.codes)
    }
}

/// Elements whose content never reaches the page as text.
const DROPPED: [&str; 18] = [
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
        let doc = Html::parse_fragment(html);
        let mut flow = Flow::new(mode, codes);
        self.block_children(*doc.root_element(), &mut flow);
        self.flush(&mut flow);
        flow.out
    }

    /// Turn the collected runs into a block of the flow's kind.
    pub(crate) fn flush(&mut self, f: &mut Flow) {
        let runs = f.runs.take();
        if runs.is_empty() {
            return;
        }
        let kind = match f.kind {
            TextKind::Heading(level) => BlockKind::Heading { level, runs },
            TextKind::Quote => BlockKind::Quote { runs },
            TextKind::Paragraph => {
                // WordPress turns a URL alone on its line into an embed (classic
                // content only; the block editor writes an embed block).
                if f.mode == Mode::Autop
                    && let [only] = runs.as_slice()
                    && only.marks.is_empty()
                    && only.href.is_none()
                    && let Some(provider) = embeds::autoembed_provider(&only.text)
                {
                    BlockKind::Embed {
                        provider,
                        url: only.text.clone(),
                    }
                } else {
                    BlockKind::Paragraph { runs }
                }
            }
        };
        f.out.push(block(kind));
    }

    pub(crate) fn block_children(&mut self, node: NodeRef<Node>, f: &mut Flow) {
        for child in node.children() {
            self.block_node(child, f);
        }
    }

    /// A node met at block level.
    pub(crate) fn block_node(&mut self, node: NodeRef<Node>, f: &mut Flow) {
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
                if let Some(list) = self.list(el, f) {
                    f.out.push(list);
                }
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
        let word = comment.trim();
        if word.starts_with("more") {
            self.issue(Issue::new(
                Level::Note,
                "more_tag",
                "the \"more\" break is not carried over (an excerpt does its job in Ferropress)",
            ));
        } else if word.starts_with("nextpage") {
            self.flush(f);
            self.issue(Issue::new(
                Level::Warning,
                "page_break_dropped",
                "a page break (<!--nextpage-->) was removed; the pages are now one",
            ));
        }
    }

    pub(crate) fn inline_children(&mut self, node: NodeRef<Node>, style: &Style, f: &mut Flow) {
        for child in node.children() {
            self.inline_node(child, style, f);
        }
    }

    /// A node inside running text.
    pub(crate) fn inline_node(&mut self, node: NodeRef<Node>, style: &Style, f: &mut Flow) {
        let Some(el) = ElementRef::wrap(node) else {
            match node.value() {
                Node::Text(t) => self.text(t, style, f),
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
                    self.flush(f);
                    self.loose_image(img, href, f);
                } else {
                    self.inline_children(node, &style.with_href(href), f);
                }
            }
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

    /// A text node, by the flow's rules.
    fn text(&mut self, text: &str, style: &Style, f: &mut Flow) {
        if f.pre {
            f.runs.preformatted(style, text);
            return;
        }
        if f.mode == Mode::Html {
            f.runs.text(style, text);
            return;
        }
        // wpautop: count the newlines between pieces of text; two or more (a blank
        // line) end the paragraph, one is a line break.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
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

    /// A list; `None` when it has no items.
    fn list(&mut self, el: ElementRef, f: &Flow) -> Option<ferropress_core::Block> {
        let ordered = el.value().name() == "ol";
        let mut items = Vec::new();
        for child in el.children() {
            let Some(child_el) = ElementRef::wrap(child) else {
                continue;
            };
            match child_el.value().name() {
                "li" => {
                    // An item is one block; a list inside it follows that block
                    // (which is how the editor nests lists).
                    let mut item = f.nested();
                    for node in child.children() {
                        let nested = ElementRef::wrap(node)
                            .filter(|e| matches!(e.value().name(), "ul" | "ol"));
                        match nested {
                            Some(nested) => {
                                self.flush(&mut item);
                                if let Some(list) = self.list(nested, f) {
                                    item.out.push(list);
                                }
                            }
                            None => self.inline_node(node, &Style::default(), &mut item),
                        }
                    }
                    self.flush(&mut item);
                    items.extend(item.out);
                }
                "ul" | "ol" => items.extend(self.list(child_el, f)),
                _ => {}
            }
        }
        (!items.is_empty()).then(|| block_with(BlockKind::List { ordered }, items))
    }

    /// A blockquote: its paragraphs as lines of one quote, its citation last.
    pub(crate) fn quote(&mut self, el: ElementRef, f: &mut Flow) {
        let outer = std::mem::replace(&mut f.kind, TextKind::Quote);
        for child in el.children() {
            match ElementRef::wrap(child) {
                Some(c) if matches!(c.value().name(), "cite" | "footer") => {
                    f.runs.separate(&Style::default());
                    f.runs.text(&Style::default(), "\u{2014} ");
                    self.inline_children(child, &Style::default(), f);
                }
                _ => self.inline_node(child, &Style::default(), f),
            }
        }
        self.flush(f);
        f.kind = outer;
    }

    /// Preformatted text: a code block, or a verse (lines of a paragraph).
    fn pre(&mut self, el: ElementRef, f: &mut Flow) {
        if el.value().has_class(
            "wp-block-verse",
            scraper::CaseSensitivity::AsciiCaseInsensitive,
        ) {
            let pre = std::mem::replace(&mut f.pre, true);
            self.inline_children(*el, &Style::default(), f);
            self.flush(f);
            f.pre = pre;
            return;
        }
        let code = el.child_elements().find(|c| c.value().name() == "code");
        let language = code
            .into_iter()
            .chain(std::iter::once(el))
            .find_map(code_language);
        let mut source = String::new();
        pre_text(*el, &mut source);
        let source = source.replace("\r\n", "\n");
        let source = source
            .strip_prefix('\n')
            .unwrap_or(&source)
            .trim_end()
            .to_owned();
        if !source.is_empty() {
            f.out.push(block(BlockKind::Code { language, source }));
        }
    }

    fn definition_list(&mut self, el: ElementRef, f: &mut Flow) {
        for child in el.child_elements() {
            match child.value().name() {
                "dt" => {
                    self.inline_children(*child, &Style::default().with_mark("bold"), f);
                    self.flush(f);
                }
                _ => {
                    self.block_children(*child, f);
                    self.flush(f);
                }
            }
        }
        self.issue(Issue::new(
            Level::Note,
            "layout_flattened",
            "a definition list became paragraphs (terms in bold)",
        ));
    }

    fn details(&mut self, el: ElementRef, f: &mut Flow) {
        for child in el.children() {
            match ElementRef::wrap(child) {
                Some(c) if c.value().name() == "summary" => {
                    self.inline_children(child, &Style::default().with_mark("bold"), f);
                    self.flush(f);
                }
                _ => self.block_node(child, f),
            }
        }
        self.flush(f);
        self.issue(Issue::new(
            Level::Note,
            "layout_flattened",
            "a collapsible section (<details>) is shown open: its summary in bold, then its content",
        ));
    }

    /// Report an element whose content does not reach Ferropress.
    pub(crate) fn dropped(&mut self, el: ElementRef) {
        let name = el.value().name();
        let why = match name {
            "form" | "input" | "button" | "select" | "textarea" => {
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

/// Whether an element is inline (its text flows in the surrounding block).
fn is_inline(name: &str) -> bool {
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

/// A code block's language, from `language-x` / `lang-x` classes or a
/// SyntaxHighlighter `brush: x` class.
fn code_language(el: ElementRef) -> Option<String> {
    let class = el.value().attr("class")?;
    let mut words = class.split_whitespace();
    while let Some(word) = words.next() {
        if let Some(lang) = word
            .strip_prefix("language-")
            .or_else(|| word.strip_prefix("lang-"))
        {
            return Some(lang.to_owned()).filter(|l| !l.is_empty());
        }
        if word == "brush:" {
            return words.next().map(|l| l.trim_end_matches(';').to_owned());
        }
        if let Some(lang) = word.strip_prefix("brush:") {
            return Some(lang.trim_end_matches(';').to_owned()).filter(|l| !l.is_empty());
        }
    }
    None
}

/// The text of a `<pre>`, as written; a `<br>` is a newline.
fn pre_text(node: NodeRef<Node>, out: &mut String) {
    for child in node.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) if e.name() == "br" => out.push('\n'),
            Node::Element(_) => pre_text(child, out),
            _ => {}
        }
    }
}
