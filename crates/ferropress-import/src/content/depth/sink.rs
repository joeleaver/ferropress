//! scraper's tree sink, wrapped to tell the bound what the tree builder did.

use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};

use ego_tree::NodeId;
use html5ever::tendril::StrTendril;
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, Tracer, TreeSink};
use html5ever::{Attribute, QualName, ns};
use scraper::{Html, HtmlTreeSink};

use super::reading::annotation_reads_html;

/// scraper's tree sink, noting whether it created elements, and able to say where
/// a comment would go without creating one.
pub(super) struct Recording {
    pub(super) inner: HtmlTreeSink,
    /// Whether an element was created since this was last cleared.
    pub(super) created: Cell<bool>,
    /// Probing: the next comment is not created, and where it would go is noted.
    pub(super) probing: Cell<bool>,
    /// Where the probe comment would have gone (`None`: not as a last child).
    pub(super) probed: Cell<Option<NodeId>>,
}

impl Recording {
    /// Whether `child` is the probe's comment. Probing may still insert other
    /// nodes: a comment ends table text, which is inserted first.
    fn is_probe(&self, child: &NodeOrText<NodeId>) -> bool {
        self.probing.get()
            && matches!(child, NodeOrText::AppendNode(id) if *id == self.inner.get_document())
    }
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
        self.created.set(true);
        self.inner.create_element(name, attrs, flags)
    }
    fn create_comment(&self, text: StrTendril) -> NodeId {
        if self.probing.get() {
            // A stand-in (see `is_probe`) stopped before it reaches the tree.
            return self.inner.get_document();
        }
        self.inner.create_comment(text)
    }
    fn create_pi(&self, target: StrTendril, data: StrTendril) -> NodeId {
        self.inner.create_pi(target, data)
    }
    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        if self.is_probe(&child) {
            self.probed.set(Some(*parent));
            return;
        }
        self.inner.append(parent, child);
    }
    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        if self.is_probe(&child) {
            self.probed.set(None);
            return;
        }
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
        if self.is_probe(&new_node) {
            self.probed.set(None);
            return;
        }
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
    /// scraper's own sink says no annotation-xml is one; the spec says one with
    /// an HTML `encoding` is.
    fn is_mathml_annotation_xml_integration_point(&self, handle: &NodeId) -> bool {
        let html = self.inner.0.borrow();
        html.tree
            .get(*handle)
            .and_then(|n| n.value().as_element())
            .is_some_and(|el| {
                el.name.ns == ns!(mathml)
                    && &*el.name.local == "annotation-xml"
                    && annotation_reads_html(el)
            })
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

/// Collects the handles the tree builder traces.
pub(super) struct Traced(pub(super) RefCell<Vec<NodeId>>);

impl Tracer for Traced {
    type Handle = NodeId;

    fn trace_handle(&self, node: &NodeId) {
        self.0.borrow_mut().push(*node);
    }
}
