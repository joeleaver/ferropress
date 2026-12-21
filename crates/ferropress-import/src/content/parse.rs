//! Parsing a fragment of HTML: into a tree when the first pass ([`super::bound`])
//! shows that is cheap, else into plain paragraphs ([`super::flat`]).

use ferropress_core::Block;
use scraper::Html;

use super::{Converter, bound, flat};

/// A fragment, parsed ([`Converter::parse_html`]).
pub(crate) enum Parsed {
    /// As [`Html::parse_fragment`] parses it.
    Tree(Html),
    /// Too deep or tangled for that: its text, as paragraphs (reported).
    Text(Vec<Block>),
}

impl Converter<'_, '_> {
    /// Parse a fragment, reporting when it is kept as plain text: when its tree,
    /// walked from the depth the conversion is at, may go past
    /// [`super::MAX_NESTING`]. Only for markup whose text is not converted from the tree
    /// (its classes are looked at, say): anything else goes through [`Self::read_html`].
    pub(crate) fn parse_html(&mut self, html: &str) -> Parsed {
        if bound::within_from(html, self.depth) {
            Parsed::Tree(Html::parse_fragment(html))
        } else {
            self.report_too_deep(Some(html));
            let text = flat::paragraphs(html, |c| self.wp_comment(c));
            if !text.is_empty() {
                self.shown_bare();
            }
            Parsed::Text(text)
        }
    }

    /// Parse a fragment and convert it with `read`, its words in the colours they keep
    /// ([`Self::text_colors`]), then account for the font size of all the text in it
    /// ([`Self::settle`]) and the colours and fonts it loses ([`Self::text_looks`]). `Err`:
    /// it was kept as plain text ([`Parsed::Text`]).
    pub(crate) fn read_html<T>(
        &mut self,
        html: &str,
        read: impl FnOnce(&mut Self, &Html) -> T,
    ) -> Result<T, Vec<Block>> {
        match self.parse_html(html) {
            Parsed::Tree(doc) => {
                let from = self.logged();
                let colors = self.text_colors(&doc);
                let outer = std::mem::replace(&mut self.colors, colors);
                let out = read(self, &doc);
                let colors = std::mem::replace(&mut self.colors, outer);
                let in_runs = self.in_runs_since(from);
                self.link_color_moved |= colors.moved(&in_runs);
                self.settle(&doc, from);
                self.text_looks(&doc, &colors, &in_runs);
                Ok(out)
            }
            Parsed::Text(text) => Err(text),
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
