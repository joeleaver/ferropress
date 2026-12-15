//! A paragraph's or heading's alignment, as WordPress writes it: the block editor's
//! `has-text-align-*` class and `textAlign` attribute, an inline `text-align`, an
//! old `align="…"` attribute, and `<center>`. Alignment is inherited the way CSS
//! inherits it, so a centred `<div>` centres the paragraphs inside it. Only the
//! values Ferropress keeps ([`TEXT_ALIGNMENTS`]) count; `start`, `end` and the like
//! leave the theme's default.

use ego_tree::NodeRef;
use ferropress_core::TEXT_ALIGNMENTS;
use scraper::{ElementRef, Node};

use super::Converter;
use super::gutenberg::GBlock;
use super::html::Flow;

/// The elements whose alignment their text takes: block-level ones (`text-align`
/// does nothing on an inline element).
const ALIGNED: [&str; 24] = [
    "p", "h1", "h2", "h3", "h4", "h5", "h6", "div", "section", "article", "header", "footer",
    "aside", "main", "nav", "address", "center", "ul", "ol", "li", "dl", "dd", "dt", "figure",
];

/// `value` as one of [`TEXT_ALIGNMENTS`], if it is one.
fn known(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    TEXT_ALIGNMENTS.iter().copied().find(|a| *a == value)
}

/// The alignment an element sets for its text, if it sets one Ferropress keeps. Its
/// inline `text-align` wins (as in a browser), then a `has-text-align-*` class, then
/// the old `align` attribute; `<center>` is centred.
pub(crate) fn of_element(el: ElementRef) -> Option<&'static str> {
    let e = el.value();
    if let Some(style) = e.attr("style") {
        // The last declaration wins, as in CSS; `!important` changes nothing here.
        let declared = style.split(';').rev().find_map(|decl| {
            let (key, value) = decl.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("text-align")
                .then(|| value.replace("!important", ""))
        });
        if let Some(value) = declared {
            return known(&value);
        }
    }
    if let Some(a) = e
        .classes()
        .find_map(|c| c.strip_prefix("has-text-align-").and_then(known))
    {
        return Some(a);
    }
    if let Some(a) = e.attr("align").and_then(known) {
        return Some(a);
    }
    (e.name() == "center").then_some("center")
}

/// The alignment a `core/paragraph` or `core/heading` block's attributes give it:
/// `textAlign` (headings, and paragraphs since WordPress 6.6), a paragraph's older
/// `align` (a heading's `align` is its width: wide or full), or
/// `style.typography.textAlign`. The saved markup's class normally says the same,
/// and wins where both are present.
pub(crate) fn of_block(b: &GBlock) -> Option<&'static str> {
    let attrs = &b.attrs;
    let typography = attrs
        .get("style")
        .and_then(|s| s.get("typography"))
        .and_then(|t| t.get("textAlign"));
    let older = (b.name == "core/paragraph")
        .then(|| attrs.get("align"))
        .flatten();
    [attrs.get("textAlign"), older, typography]
        .into_iter()
        .flatten()
        .find_map(|v| v.as_str().and_then(known))
}

impl Converter<'_, '_> {
    /// Entering `node` at block level: if it sets an alignment other than the flow's,
    /// end the text so far (it keeps the alignment it was written under) and take the
    /// new one. Answers the alignment to go back to afterwards ([`Self::align_out`]).
    /// Kept out of line so the recursive walk's frame stays small.
    #[inline(never)]
    pub(crate) fn align_in(
        &mut self,
        node: NodeRef<Node>,
        f: &mut Flow,
    ) -> Option<Option<&'static str>> {
        let el = ElementRef::wrap(node)?;
        if !ALIGNED.contains(&el.value().name()) {
            return None;
        }
        let own = of_element(el)?;
        if f.align == Some(own) {
            return None;
        }
        self.flush(f);
        Some(f.align.replace(own))
    }

    /// Leaving the element [`Self::align_in`] entered: its text ends with it, and the
    /// flow takes back the alignment it had.
    #[inline(never)]
    pub(crate) fn align_out(&mut self, outer: Option<Option<&'static str>>, f: &mut Flow) {
        if let Some(outer) = outer {
            self.flush(f);
            f.align = outer;
        }
    }
}
