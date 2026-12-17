//! Structured text: lists, quotes, preformatted text (code and verse),
//! definition lists and `<details>`, as the HTML walker ([`super::html`]) meets
//! them.

use ego_tree::NodeRef;
use scraper::{ElementRef, Node};

use ferropress_core::BlockKind;

use super::font_size::SIZE_ATTR;
use super::html::{Flow, TextKind};
use super::inline::Style;
use super::{Converter, block, block_with, text_align};
use crate::report::{Issue, Level};

impl Converter<'_, '_> {
    /// A list (nothing when it has no items). Nested past
    /// [`super::MAX_NESTING`], its text instead, as paragraphs.
    pub(crate) fn list(&mut self, el: ElementRef, f: &Flow) -> Vec<ferropress_core::Block> {
        if !self.enter() {
            let mut text = f.nested();
            self.flat_text(*el, &Style::default(), &mut text);
            self.flush(&mut text);
            return text.out;
        }
        let list = self.list_items(el, f);
        self.leave();
        list.into_iter().collect()
    }

    fn list_items(&mut self, el: ElementRef, f: &Flow) -> Option<ferropress_core::Block> {
        let ordered = el.value().name() == "ol";
        // The alignment its items' text inherits: the list's own, else the flow's. (Its
        // own font size is the flow's already.)
        let list_align = text_align::of_element(el).or(f.align);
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
                    item.align = text_align::of_element(child_el).or(list_align);
                    let item_size = self.size_in(child, &mut item);
                    for node in child.children() {
                        let nested = ElementRef::wrap(node)
                            .filter(|e| matches!(e.value().name(), "ul" | "ol"));
                        match nested {
                            Some(nested) => {
                                self.flush(&mut item);
                                // The nested list's own size, for its items only.
                                let size = self.size_in(node, &mut item);
                                let list = self.list(nested, &item);
                                item.out.extend(list);
                                self.size_out(size, &mut item);
                            }
                            None => self.inline_node(node, &Style::default(), &mut item),
                        }
                    }
                    self.flush(&mut item);
                    self.size_out(item_size, &mut item);
                    items.extend(item.out);
                }
                "ul" | "ol" => {
                    let mut within = f.nested();
                    within.align = list_align;
                    let size = self.size_in(child, &mut within);
                    let list = self.list(child_el, &within);
                    within.out.extend(list);
                    self.size_out(size, &mut within);
                    items.extend(within.out);
                }
                // Items a block in the list saved, with the size it gave them
                // ([`super::font_size::saved_html`]).
                _ if child_el.value().attr(SIZE_ATTR).is_some() => {
                    let mut within = f.nested();
                    within.align = list_align;
                    let size = self.size_in(child, &mut within);
                    let list = self.list_items(child_el, &within);
                    self.size_out(size, &mut within);
                    items.extend(list.into_iter().flat_map(|l| l.children));
                }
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
    pub(crate) fn pre(&mut self, el: ElementRef, f: &mut Flow) {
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

    pub(crate) fn definition_list(&mut self, el: ElementRef, f: &mut Flow) {
        for child in el.child_elements() {
            let size = self.size_in(*child, f);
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
            self.size_out(size, f);
        }
        self.issue(Issue::new(
            Level::Note,
            "layout_flattened",
            "a definition list became paragraphs (terms in bold)",
        ));
    }

    pub(crate) fn details(&mut self, el: ElementRef, f: &mut Flow) {
        for child in el.children() {
            match ElementRef::wrap(child) {
                Some(c) if c.value().name() == "summary" => {
                    let size = self.size_in(child, f);
                    self.inline_children(child, &Style::default().with_mark("bold"), f);
                    self.flush(f);
                    self.size_out(size, f);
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
    // Iterative: a `<pre>` may hold arbitrarily deep markup.
    for edge in node.traverse() {
        if let ego_tree::iter::Edge::Open(n) = edge {
            match n.value() {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) if e.name() == "br" => out.push('\n'),
                _ => {}
            }
        }
    }
}
