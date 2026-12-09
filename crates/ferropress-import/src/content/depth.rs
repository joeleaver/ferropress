//! Parsing HTML with its nesting bounded.
//!
//! The HTML parser's tree builder checks its stack of open elements as it handles
//! each tag, so markup nested hundreds of thousands deep costs time that grows with
//! the square of its depth: a one-megabyte body of `<div>`s never finishes. No real
//! post nests anywhere near [`MAX_NESTING`], so the parse is bounded while the tree
//! is built: html5ever's own tokenizer and tree builder run as usual, and after each
//! token, every element that token opened deeper than the limit is closed again at
//! once (by handing the tree builder its end tag). What would have gone inside it
//! goes beside it instead, one level up, so the tree builder's stack never grows
//! past the limit by more than one token's worth of elements.
//!
//! Nothing is taken out of the markup, so no text, comment, CDATA section or
//! attribute value can be lost or altered, and the tokenizer reads raw text
//! (`<script>`, `<textarea>`…) exactly as the tree builder tells it to. Only the
//! nesting changes: a deep element keeps its attributes but not its content, which
//! the converter walks as if the element were not there, and reports.

use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};

use ego_tree::NodeId;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{
    ElementFlags, NodeOrText, QuirksMode, TreeBuilder, TreeBuilderOpts, TreeSink, create_element,
};
use html5ever::{Attribute, LocalName, QualName, TokenizerResult, local_name, ns};
use scraper::{Html, HtmlTreeSink};

use super::{Converter, MAX_NESTING};

/// HTML elements the tree builder inserts without opening: they never hold
/// anything, so they are never closed.
const NEVER_OPEN: [&str; 19] = [
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr", "form",
];

/// The formatting elements, which an end tag may re-create (the adoption agency
/// algorithm): of the elements an end tag creates, only these are left open.
const FORMATTING: [&str; 14] = [
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

/// scraper's tree sink, noting each element it creates so the parse can check
/// where it ended up.
struct Recording {
    inner: HtmlTreeSink,
    created: RefCell<Vec<NodeId>>,
}

impl TreeSink for Recording {
    type Handle = NodeId;
    type Output = Html;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> Html {
        self.inner.finish()
    }
    fn parse_error(&self, msg: Cow<'static, str>) {
        self.inner.parse_error(msg);
    }
    fn get_document(&self) -> NodeId {
        self.inner.get_document()
    }
    fn elem_name<'a>(&'a self, target: &'a NodeId) -> Ref<'a, QualName> {
        self.inner.elem_name(target)
    }
    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> NodeId {
        let id = self.inner.create_element(name, attrs, flags);
        self.created.borrow_mut().push(id);
        id
    }
    fn create_comment(&self, text: StrTendril) -> NodeId {
        self.inner.create_comment(text)
    }
    fn create_pi(&self, target: StrTendril, data: StrTendril) -> NodeId {
        self.inner.create_pi(target, data)
    }
    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        self.inner.append(parent, child);
    }
    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        self.inner
            .append_based_on_parent_node(element, prev_element, child);
    }
    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        self.inner
            .append_doctype_to_document(name, public_id, system_id);
    }
    fn mark_script_already_started(&self, node: &NodeId) {
        self.inner.mark_script_already_started(node);
    }
    fn pop(&self, node: &NodeId) {
        self.inner.pop(node);
    }
    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        self.inner.get_template_contents(target)
    }
    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        self.inner.same_node(x, y)
    }
    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.inner.set_quirks_mode(mode);
    }
    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        self.inner.append_before_sibling(sibling, new_node);
    }
    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        self.inner.add_attrs_if_missing(target, attrs);
    }
    fn associate_with_form(
        &self,
        target: &NodeId,
        form: &NodeId,
        nodes: (&NodeId, Option<&NodeId>),
    ) {
        self.inner.associate_with_form(target, form, nodes);
    }
    fn remove_from_parent(&self, target: &NodeId) {
        self.inner.remove_from_parent(target);
    }
    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        self.inner.reparent_children(node, new_parent);
    }
    fn is_mathml_annotation_xml_integration_point(&self, handle: &NodeId) -> bool {
        self.inner
            .is_mathml_annotation_xml_integration_point(handle)
    }
    fn set_current_line(&self, line_number: u64) {
        self.inner.set_current_line(line_number);
    }
    fn allow_declarative_shadow_roots(&self, intended_parent: &NodeId) -> bool {
        self.inner.allow_declarative_shadow_roots(intended_parent)
    }
    fn attach_declarative_shadow(
        &self,
        location: &NodeId,
        template: &NodeId,
        attrs: &[Attribute],
    ) -> bool {
        self.inner
            .attach_declarative_shadow(location, template, attrs)
    }
    fn maybe_clone_an_option_into_selectedcontent(&self, option: &NodeId) {
        self.inner
            .maybe_clone_an_option_into_selectedcontent(option);
    }
}

/// The tree builder, with every element a token opens too deep closed again.
struct Bounded {
    builder: TreeBuilder<NodeId, Recording>,
    /// Inside an element whose content the tokenizer reads as raw text: the tree
    /// builder takes nothing but that text and the element's end tag until then.
    raw: Cell<bool>,
    /// Whether any element was closed early.
    flattened: Cell<bool>,
}

impl TokenSink for Bounded {
    type Handle = NodeId;

    fn process_token(&self, token: Token, line_number: u64) -> TokenSinkResult<NodeId> {
        let (start, end, self_closing) = match &token {
            Token::TagToken(tag) => (
                tag.kind == TagKind::StartTag,
                tag.kind == TagKind::EndTag,
                tag.self_closing,
            ),
            _ => (false, false, false),
        };
        let eof = matches!(token, Token::EOFToken);
        let result = self.builder.process_token(token, line_number);
        if self.raw.get() {
            // Raw text goes on until its element's end tag (or, after
            // `<plaintext>`, for ever).
            if end {
                self.raw.set(false);
                self.close_deep(&Opened::default());
            }
        } else if !matches!(
            result,
            TokenSinkResult::Continue | TokenSinkResult::Script(_)
        ) {
            // The token opened a raw-text element: the tree builder must see its
            // text and end tag before anything else. What else the token opened is
            // checked then; the raw-text element itself (the token's own, so the
            // last created) holds no elements and is left alone.
            self.raw.set(true);
            self.builder.sink.created.borrow_mut().pop();
        } else if !eof {
            self.close_deep(&Opened {
                by_end_tag: end,
                self_closing: start && self_closing,
            });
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

/// What the token that created the elements was.
#[derive(Default)]
struct Opened {
    /// An end tag: it creates elements only to close them (`</p>` with no `<p>`
    /// open), except the formatting elements it re-creates.
    by_end_tag: bool,
    /// A self-closing start tag: in SVG or MathML, its element is never opened.
    self_closing: bool,
}

impl Bounded {
    /// Close, deepest first, each element the last tokens opened past the limit.
    fn close_deep(&self, opened: &Opened) {
        let created = std::mem::take(&mut *self.builder.sink.created.borrow_mut());
        let last = created.last().copied();
        let deep: Vec<LocalName> = {
            let html = self.builder.sink.inner.0.borrow();
            created
                .iter()
                .rev()
                .filter_map(|&id| {
                    let node = html.tree.get(id)?;
                    let el = node.value().as_element()?;
                    let name = &el.name;
                    let is_html = name.ns == ns!(html);
                    let never_open = (is_html && NEVER_OPEN.contains(&&*name.local))
                        || (opened.self_closing && !is_html && Some(id) == last)
                        || (opened.by_end_tag && !(is_html && FORMATTING.contains(&&*name.local)));
                    // An element in another namespace than its parent (`<svg>`,
                    // `<math>`, HTML inside `<foreignObject>`) changes how what
                    // follows is read (CDATA is text only in SVG and MathML), so
                    // it stays; its own children are bounded in their turn.
                    let boundary = node
                        .parent()
                        .and_then(|p| p.value().as_element().map(|p| p.name.ns != name.ns))
                        .unwrap_or(false);
                    let depth = node
                        .ancestors()
                        .filter(|a| a.value().is_element())
                        .take(MAX_NESTING + 1)
                        .count();
                    (!never_open && !boundary && depth > MAX_NESTING)
                        .then(|| LocalName::from(name.local.to_ascii_lowercase()))
                })
                .collect()
        };
        for name in deep {
            self.flattened.set(true);
            let close = Tag {
                kind: TagKind::EndTag,
                name,
                self_closing: false,
                attrs: Vec::new(),
                had_duplicate_attributes: false,
            };
            // An end tag never switches the tokenizer's state.
            let _ = self.builder.process_token(Token::TagToken(close), 0);
        }
        // What those end tags created (formatting elements re-created out of
        // order) is not followed further: the next token's own elements land
        // below them and are closed in their turn.
        self.builder.sink.created.borrow_mut().clear();
    }
}

/// Parse a fragment as [`Html::parse_fragment`] does, with its nesting bounded;
/// `true` when that closed elements early. Linear in the length of `html`.
pub(crate) fn parse_bounded(html: &str) -> (Html, bool) {
    let sink = Recording {
        inner: HtmlTreeSink::new(Html::new_fragment()),
        created: RefCell::new(Vec::new()),
    };
    let context = create_element(
        &sink,
        QualName::new(None, ns!(html), local_name!("body")),
        Vec::new(),
    );
    let builder = TreeBuilder::new_for_fragment(sink, context, None, TreeBuilderOpts::default());
    builder.sink.created.borrow_mut().clear();
    let tokenizer_opts = TokenizerOpts {
        initial_state: Some(builder.tokenizer_state_for_context_elem(false)),
        ..TokenizerOpts::default()
    };
    let tokenizer = Tokenizer::new(
        Bounded {
            builder,
            raw: Cell::new(false),
            flattened: Cell::new(false),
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
mod tests {
    use super::*;

    /// The deepest element nesting in a parsed fragment (its root counts 0).
    fn max_depth(doc: &Html) -> usize {
        doc.tree
            .nodes()
            .filter(|n| n.value().is_element())
            .map(|n| n.ancestors().filter(|a| a.value().is_element()).count())
            .max()
            .unwrap_or(0)
    }

    fn same_as_unbounded(html: &str) {
        let (doc, flattened) = parse_bounded(html);
        assert!(!flattened, "{html}");
        assert_eq!(doc.html(), Html::parse_fragment(html).html(), "{html}");
    }

    #[test]
    fn ordinary_markup_parses_as_scraper_parses_it() {
        same_as_unbounded("<div><p>a<p>b</div><ul><li>1<li>2</ul>");
        same_as_unbounded("<p><b>bold <i>both</b> italic</i></p><table><td>cell</table>");
        same_as_unbounded("<script>if (a<b && c>d) {}</script><textarea><div></textarea>");
        same_as_unbounded("<svg><g/><circle r=1></circle></svg><br/><img src=x>1 < 2");
        same_as_unbounded(&"<p>unclosed ".repeat(10_000));
    }

    #[test]
    fn deep_markup_is_flattened_keeping_its_text() {
        let html = format!("{}<p>deep</p>", "<div>".repeat(MAX_NESTING + 10));
        let (doc, flattened) = parse_bounded(&html);
        assert!(flattened);
        assert!(max_depth(&doc) <= MAX_NESTING + 1);
        assert!(doc.root_element().text().any(|t| t == "deep"));
    }

    #[test]
    fn deep_markup_keeps_comments_cdata_and_attributes() {
        let inner = concat!(
            "<!-- </div> <p>x -->",
            "<svg><text><![CDATA[ a < b </div> ]]></text></svg>",
            r#"<a title="a > b <div> 'q'" data-x='say "hi"' href="/x">link</a>"#,
        );
        let (doc, flattened) = parse_bounded(&format!("{}{inner}", "<div>".repeat(300)));
        assert!(flattened);
        let (shallow, _) = parse_bounded(inner);
        let comments = |doc: &Html| -> Vec<String> {
            doc.tree
                .nodes()
                .filter_map(|n| n.value().as_comment().map(|c| c.to_string()))
                .collect()
        };
        assert_eq!(comments(&doc), [" </div> <p>x "]);
        assert!(doc.root_element().text().any(|t| t == " a < b </div> "));
        let a = |doc: &Html| -> Vec<(String, String)> {
            let sel = scraper::Selector::parse("a").expect("a selector");
            let a = doc.select(&sel).next().expect("the link");
            a.value()
                .attrs()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect()
        };
        assert_eq!(a(&doc), a(&shallow));
        assert_eq!(comments(&doc), comments(&shallow));
    }

    #[test]
    fn deep_markup_is_linear() {
        for deep in [
            "<div>".repeat(20_000) + "text",
            "<b>".repeat(20_000) + "text",
            "<div><b id=x>".repeat(20_000) + "text",
            "<table><tr><td>".repeat(10_000) + "text",
            "<svg><g>".repeat(20_000) + "text",
            "<svg><foreignObject><div>".repeat(10_000) + "text",
            "<math><mi><svg><desc>".repeat(10_000) + "text",
        ] {
            let started = std::time::Instant::now();
            let (doc, flattened) = parse_bounded(&deep);
            assert!(flattened);
            assert!(doc.root_element().text().any(|t| t.contains("text")));
            assert!(
                max_depth(&doc) <= 2 * MAX_NESTING + 2,
                "{}",
                max_depth(&doc)
            );
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
        }
    }
}
