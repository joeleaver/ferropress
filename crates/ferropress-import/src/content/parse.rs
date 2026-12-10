//! Parsing a fragment of HTML: into a tree when the first pass ([`super::bound`])
//! shows that is cheap, else into plain paragraphs ([`super::flat`]).

use ferropress_core::Block;
use scraper::Html;

use super::{Converter, bound, flat};

/// A parsed fragment.
pub(crate) enum Parsed {
    /// As [`Html::parse_fragment`] parses it.
    Tree(Html),
    /// Too deep or tangled for that: its text, as paragraphs (reported).
    Text(Vec<Block>),
}

impl Converter<'_, '_> {
    /// Parse a fragment, reporting when it is kept as plain text: when its tree,
    /// walked from the depth the conversion is at, may go past
    /// [`super::MAX_NESTING`].
    pub(crate) fn parse_html(&mut self, html: &str) -> Parsed {
        if bound::within_from(html, self.depth) {
            Parsed::Tree(Html::parse_fragment(html))
        } else {
            self.report_too_deep(Some(html));
            Parsed::Text(flat::paragraphs(html, |c| self.wp_comment(c)))
        }
    }
}

/// The text of a fragment, whitespace collapsed, as one line.
pub(crate) fn plain_text(html: &str) -> String {
    if bound::within_limit(html) {
        let doc = Html::parse_fragment(html);
        let text: String = doc.root_element().text().collect();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        flat::plain_text(html)
    }
}
