//! Parsing HTML with its nesting bounded.
//!
//! The HTML parser's tree builder checks its stack of open elements as it handles
//! each tag, so markup nested hundreds of thousands deep costs time that grows with
//! the square of its depth: a one-megabyte body of `<div>`s never finishes. No real
//! post nests anywhere near [`MAX_NESTING`], so the parse is bounded while the tree
//! is built: html5ever's own tokenizer and tree builder run as usual, and after each
//! token that created elements, while the tree builder's current node (the top of
//! its stack of open elements) lies deeper than the limit, it is closed again (by
//! handing the tree builder its end tag). What would have gone inside it goes
//! beside it instead, one level up, so the tree builder's stack never grows past
//! the limit by more than a few elements.
//!
//! Only the current node is ever closed, so an end tag never reaches past it to a
//! shallower element of the same name. It is found by asking the tree builder
//! where a comment would go, which is always the current node (the comment itself
//! never reaches the tree); the open elements under it are read from the handles
//! the tree builder traces. When the markup's own end tag for an element closed
//! early comes, it has nothing left to close, so it is dropped rather than left
//! to close a shallower element of that name.
//!
//! An element is closed only where what follows is read the same way where it
//! lands ([`Reading`]): SVG, MathML and their integration points
//! (`<foreignObject>`, `<mi>`, `<annotation-xml encoding="text/html">`…) change
//! whether `<script>` is raw text and whether CDATA is text, and tables, their
//! parts, `<select>` and `<template>` change the tree builder's insertion mode.
//! Such an element is closed together with the open elements under it down to
//! the nearest one that reads content as it does, or else stays open. A table,
//! its body or a row always stays open, as text there goes before the table.

//! Nothing is taken out of the markup, so no text, comment, CDATA section or
//! attribute value can be lost or altered, and the tokenizer reads raw text
//! (`<script>`, `<textarea>`…) exactly as the tree builder tells it to. Only the
//! nesting changes: a deep element keeps its attributes but not its content, which
//! the converter walks as if the element were not there, and reports.

mod reading;
mod sink;

use std::cell::{Cell, RefCell};

use ego_tree::NodeId;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts, TreeSink, create_element};
use html5ever::{LocalName, QualName, TokenizerResult, local_name, ns};
use scraper::node::Element;
use scraper::{Html, HtmlTreeSink, Node};

use super::{Converter, MAX_NESTING};
use reading::{Mode, READINGS, Reading};
use sink::{Recording, Traced};

/// The tree builder, with every element a token opens too deep closed again.
struct Bounded {
    builder: TreeBuilder<NodeId, Recording>,
    /// Inside an element whose content the tokenizer reads as raw text: the tree
    /// builder takes nothing but that text and the element's end tag until then.
    raw: Cell<bool>,
    /// Whether any element was closed early.
    flattened: Cell<bool>,
    /// The elements closed early that the markup has not closed yet, outermost
    /// first, each with the element their content went into instead.
    ghosts: RefCell<Vec<(NodeId, LocalName)>>,
}

impl TokenSink for Bounded {
    type Handle = NodeId;

    fn process_token(&self, token: Token, line_number: u64) -> TokenSinkResult<NodeId> {
        let end = matches!(&token, Token::TagToken(tag) if tag.kind == TagKind::EndTag);
        let eof = matches!(token, Token::EOFToken);
        if let Token::TagToken(tag) = &token
            && end
            && !self.raw.get()
            && self.ends_closed_early(&tag.name)
        {
            return TokenSinkResult::Continue;
        }
        let result = self.builder.process_token(token, line_number);
        if self.raw.get() {
            // Raw text goes on until its element's end tag (or, after
            // `<plaintext>`, for ever).
            if end {
                self.raw.set(false);
                self.close_deep();
            }
        } else if !matches!(
            result,
            TokenSinkResult::Continue | TokenSinkResult::Script(_)
        ) {
            // The token opened a raw-text element: the tree builder must see its
            // text and end tag before anything else, so what else the token opened
            // is checked then.
            self.raw.set(true);
        } else if !eof {
            self.close_deep();
        }
        result
    }

    fn end(&self) {
        self.builder.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.builder
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

impl Bounded {
    /// While the last tokens left a current node past the limit, close it (with the
    /// elements above it that read content otherwise, see [`Reading`]).
    fn close_deep(&self) {
        let sink = &self.builder.sink;
        // Only a token that created elements can have pushed one past the limit.
        if !sink.created.replace(false) {
            return;
        }
        // Innermost first.
        let mut closed = Vec::new();
        'closing: while let Some(chain) = self.current().and_then(|cur| self.closing(cur)) {
            for (id, name) in chain {
                if self.current() != Some(id) {
                    break 'closing;
                }
                self.flattened.set(true);
                let close = Tag {
                    kind: TagKind::EndTag,
                    name: name.clone(),
                    self_closing: false,
                    attrs: Vec::new(),
                    had_duplicate_attributes: false,
                };
                // An end tag never switches the tokenizer's state.
                let _ = self.builder.process_token(Token::TagToken(close), 0);
                if self.current() == Some(id) {
                    // Its end tag did not close it: leave it for a later token.
                    break 'closing;
                }
                closed.push(name);
            }
        }
        sink.created.set(false);
        if let Some(landed) = (!closed.is_empty()).then(|| self.current()).flatten() {
            let mut ghosts = self.ghosts.borrow_mut();
            ghosts.extend(closed.into_iter().rev().map(|name| (landed, name)));
        }
    }

    /// Whether the markup's end tag `name` is for an element closed early, which
    /// it still has open: then that end tag has nothing left to close, and must
    /// not close an element of the same name further up instead (a `</template>`
    /// ending the template around it, so that what follows lands elsewhere).
    fn ends_closed_early(&self, name: &LocalName) -> bool {
        let mut ghosts = self.ghosts.borrow_mut();
        if ghosts.is_empty() {
            return false;
        }
        let Some(cur) = self.current() else {
            return false;
        };
        // Only those whose content went into the current node count: the end tag
        // would close whatever opened since. Those whose content went into an
        // element since closed are forgotten.
        let mut open = None;
        while let Some(&(landed, _)) = ghosts.last() {
            if landed == cur {
                break;
            }
            let open = open.get_or_insert_with(|| self.open_elements(cur).unwrap_or_default());
            if open.contains(&landed) {
                return false;
            }
            ghosts.pop();
        }
        let here = ghosts
            .iter()
            .rposition(|&(landed, _)| landed != cur)
            .map_or(0, |at| at + 1);
        match ghosts[here..].iter().rposition(|(_, n)| n == name) {
            Some(at) => {
                ghosts.truncate(here + at);
                true
            }
            None => false,
        }
    }

    /// The tree builder's current node: where a comment would go.
    fn current(&self) -> Option<NodeId> {
        let sink = &self.builder.sink;
        sink.probing.set(true);
        sink.probed.set(None);
        let _ = self
            .builder
            .process_token(Token::CommentToken(StrTendril::new()), 0);
        sink.probing.set(false);
        let parent = sink.probed.take()?;
        let html = sink.inner.0.borrow();
        let node = html.tree.get(parent)?;
        match node.value() {
            Node::Element(_) => Some(parent),
            // A template's content goes in a fragment inside the template.
            Node::Fragment => node
                .parent()
                .filter(|t| t.value().is_element())
                .map(|t| t.id()),
            _ => None,
        }
    }

    /// The stack of open elements, the current node `cur` last. The tree builder
    /// traces the document, then its open elements in order, then other elements
    /// it keeps (formatting elements, the form), so the stack runs from the
    /// first handle after the document up to `cur`, which it holds once.
    fn open_elements(&self, cur: NodeId) -> Option<Vec<NodeId>> {
        let traced = Traced(RefCell::default());
        self.builder.trace_handles(&traced);
        let traced = traced.0.into_inner();
        let top = traced.iter().skip(1).position(|&id| id == cur)?;
        Some(traced[1..=top + 1].to_vec())
    }

    /// The elements to close, current node first, when it lies past the limit:
    /// it and the open elements under it down to the nearest one that reads
    /// content as it does (see [`Reading`]). `None` when it is shallow enough or
    /// none such is near.
    fn closing(&self, cur: NodeId) -> Option<Vec<(NodeId, LocalName)>> {
        let stack = self.open_elements(cur)?;
        let html = self.builder.sink.inner.0.borrow();
        let node = html.tree.get(cur)?;
        let depth = node
            .ancestors()
            .filter(|a| a.value().is_element())
            .take(MAX_NESTING + 1)
            .count();
        if depth <= MAX_NESTING {
            return None;
        }
        let mut open = Vec::with_capacity(stack.len());
        let mut mode = Mode::Body;
        for &id in &stack {
            let node = html.tree.get(id)?;
            let el = node.value().as_element()?;
            if el.name.ns == ns!(html) {
                mode = Mode::set_by(node, el).unwrap_or(mode);
            }
            open.push((id, el, Reading::of(el, mode)));
        }
        let (_, _, reading) = *open.last()?;
        if reading == Reading::Fostering {
            // What follows goes before the table: closing this would put it
            // before a shallower one, out of order. Inside a table, cells or
            // captions come between such elements and are closed in their turn.
            return None;
        }
        let lower = |el: &Element| LocalName::from(el.name.local.to_ascii_lowercase());
        let mut chain = Vec::new();
        for &(id, el, r) in open.iter().rev().take(READINGS + 1) {
            if r == reading && !chain.is_empty() {
                return Some(chain);
            }
            chain.push((id, lower(el)));
        }
        None
    }
}

/// Parse a fragment as [`Html::parse_fragment`] does, with its nesting bounded;
/// `true` when that closed elements early. Linear in the length of `html`.
pub(crate) fn parse_bounded(html: &str) -> (Html, bool) {
    let sink = Recording {
        inner: HtmlTreeSink::new(Html::new_fragment()),
        created: Cell::new(false),
        probing: Cell::new(false),
        probed: Cell::new(None),
    };
    let context = create_element(
        &sink,
        QualName::new(None, ns!(html), local_name!("body")),
        Vec::new(),
    );
    let builder = TreeBuilder::new_for_fragment(sink, context, None, TreeBuilderOpts::default());
    builder.sink.created.set(false);
    let tokenizer_opts = TokenizerOpts {
        initial_state: Some(builder.tokenizer_state_for_context_elem(false)),
        ..TokenizerOpts::default()
    };
    let tokenizer = Tokenizer::new(
        Bounded {
            builder,
            raw: Cell::new(false),
            flattened: Cell::new(false),
            ghosts: RefCell::default(),
        },
        tokenizer_opts,
    );
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(html));
    while let TokenizerResult::Script(_) = tokenizer.feed(&input) {}
    tokenizer.end();
    let bounded = tokenizer.sink;
    let flattened = bounded.flattened.get();
    (bounded.builder.sink.finish(), flattened)
}

impl Converter<'_, '_> {
    /// Parse a fragment with its nesting bounded, reporting when that flattened it.
    pub(crate) fn parse_html(&mut self, html: &str) -> Html {
        let (doc, flattened) = parse_bounded(html);
        if flattened {
            self.report_too_deep();
        }
        doc
    }
}

#[cfg(test)]
mod tests;
