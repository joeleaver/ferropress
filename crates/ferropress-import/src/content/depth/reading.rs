//! How the tree builder reads what follows the current node, which decides
//! where an element may be closed early ([`super`]).

use ego_tree::NodeRef;
use html5ever::ns;
use scraper::Node;
use scraper::node::Element;

/// How the tree builder and tokenizer read what follows while an element is the
/// current node: closing an element moves what follows into its parent, which must
/// read it the same way, or what follows could be read as other markup (a
/// `<script>` as SVG, not raw text) or put elsewhere (text in a table row goes
/// before the table).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reading {
    /// HTML, in the insertion mode the open elements set.
    Html(Mode),
    /// `<table>`, `<tbody>`, `<thead>`, `<tfoot>`, `<tr>`: text and most tags go
    /// before the table (they are foster-parented).
    Fostering,
    Svg,
    /// `<foreignObject>`, `<desc>`, `<title>`: an HTML integration point.
    SvgHtml,
    Math,
    /// `<mi>`, `<mo>`, `<mn>`, `<ms>`, `<mtext>`: a MathML text integration point.
    MathText,
    /// `<annotation-xml>`, where `<svg>` starts SVG.
    MathAnnotation,
    /// `<annotation-xml>` with an HTML `encoding`: an HTML integration point.
    MathAnnotationHtml,
}

/// The tree builder's insertion mode: set by the nearest open element that sets
/// one, as "reset the insertion mode appropriately" finds it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Body,
    Table,
    TableBody,
    Row,
    Cell,
    Caption,
    ColumnGroup,
    Select,
    /// A template whose content has not yet set its mode.
    Template,
}

/// How many [`Reading`]s there are: among this many ancestors and the element,
/// two read alike.
pub(super) const READINGS: usize = 16;

impl Mode {
    /// The mode an open HTML element sets, if it sets one.
    pub(super) fn set_by(node: NodeRef<'_, Node>, el: &Element) -> Option<Mode> {
        Some(match &*el.name.local {
            "template" => Mode::in_template(node),
            "table" => Mode::Table,
            "tbody" | "thead" | "tfoot" => Mode::TableBody,
            "tr" => Mode::Row,
            "td" | "th" => Mode::Cell,
            "caption" => Mode::Caption,
            "colgroup" => Mode::ColumnGroup,
            "select" => Mode::Select,
            _ => return None,
        })
    }

    /// The mode inside a template: set by the first start tag in it that is not
    /// one the head takes (the template's first such element).
    fn in_template(template: NodeRef<'_, Node>) -> Mode {
        const HEAD: [&str; 10] = [
            "base", "basefont", "bgsound", "link", "meta", "noframes", "script", "style",
            "template", "title",
        ];
        let first = template
            .first_child()
            .into_iter()
            .flat_map(|contents| contents.children())
            .filter_map(|n| n.value().as_element())
            .find(|el| el.name.ns != ns!(html) || !HEAD.contains(&&*el.name.local));
        match first.map(|el| (el.name.ns == ns!(html), &*el.name.local)) {
            None => Mode::Template,
            Some((true, "caption" | "colgroup" | "tbody" | "tfoot" | "thead")) => Mode::Table,
            Some((true, "col")) => Mode::ColumnGroup,
            Some((true, "tr")) => Mode::TableBody,
            Some((true, "td" | "th")) => Mode::Row,
            Some(_) => Mode::Body,
        }
    }
}

impl Reading {
    /// How content is read while `el` is the current node, in insertion mode
    /// `mode` (which an HTML `el` may set itself).
    pub(super) fn of(el: &Element, mode: Mode) -> Reading {
        let name = &*el.name.local;
        if el.name.ns == ns!(svg) {
            match name {
                "foreignObject" | "desc" | "title" => Reading::SvgHtml,
                _ => Reading::Svg,
            }
        } else if el.name.ns == ns!(mathml) {
            match name {
                "mi" | "mo" | "mn" | "ms" | "mtext" => Reading::MathText,
                "annotation-xml" if annotation_reads_html(el) => Reading::MathAnnotationHtml,
                "annotation-xml" => Reading::MathAnnotation,
                _ => Reading::Math,
            }
        } else if matches!(name, "table" | "tbody" | "thead" | "tfoot" | "tr") {
            Reading::Fostering
        } else {
            Reading::Html(mode)
        }
    }
}

/// Whether a MathML `<annotation-xml>` is an HTML integration point: its
/// `encoding` says HTML.
pub(super) fn annotation_reads_html(el: &Element) -> bool {
    el.attr("encoding").is_some_and(|e| {
        e.eq_ignore_ascii_case("text/html") || e.eq_ignore_ascii_case("application/xhtml+xml")
    })
}
