//! Text colour kept from the old site (`docs/import.md`, *Text colour*).
//!
//! The colour words are drawn in is kept on their runs when they become part of a
//! paragraph, heading, quote or picture caption, as the active theme's colour of that name
//! or as the exact colour the author chose:
//!
//! - **a WordPress palette colour** (`has-vivid-red-color`, or
//!   `var(--wp--preset--color--vivid-red)`) is the theme's colour whose name is the slug's,
//!   case and hyphens aside ([`matching_color`]); a slug the theme doesn't declare is
//!   WordPress's own default palette's exact colour, when it is one of those;
//! - **an exact colour** (inline `color:`, `<font color>`) is its hex value
//!   ([`ferropress_core::exact_css_color`]), a CSS keyword (`red`) included, so a body never confuses a CSS
//!   keyword with a theme's colour of the same name.
//!
//! The colour in effect is the nearest one around the words, as in CSS. A link's words are
//! the exception, also as in CSS: a theme gives links a colour of their own, which beats
//! one a link would inherit, so a link's words keep only a colour set on the `<a>` or
//! inside it, or else the *Link* colour of the nearest block around it that sets one
//! ([`super::gutenberg::LINK_COLOR_ATTR`]). A colour is not kept
//! where a real background is in effect, on the element or around it up to the block
//! (any colour but a transparent one, a highlight, a gradient): the two were chosen
//! together, and the theme draws no background. A colour that can't be kept (a palette slug
//! of the old theme's own, a `var(…)`) is reported with the others ([`super::text_look`]).
//!
//! [`Converter::text_colors`] decides, for each text node of a document, the colour its
//! words keep, before the document is converted; the conversion puts it on the runs
//! ([`Colors::of`]), and the account of where the words went
//! ([`super::font_size::worn`]) tells which runs kept theirs.

use std::collections::HashMap;
use std::rc::Rc;

use ego_tree::{NodeId, NodeRef, Tree};
use scraper::{ElementRef, Html, Node};

use super::Converter;
use super::html::DROPPED;
use super::text_look::{block_link_color, takes_link_color};

/// WordPress's default palette, as its slugs' exact colours: what a block showed for a
/// slug the old theme didn't redefine.
const WP_PALETTE: [(&str, &str); 12] = [
    ("black", "#000000"),
    ("cyan-bluish-gray", "#abb8c3"),
    ("white", "#ffffff"),
    ("pale-pink", "#f78da7"),
    ("vivid-red", "#cf2e2e"),
    ("luminous-vivid-orange", "#ff6900"),
    ("luminous-vivid-amber", "#fcb900"),
    ("light-green-cyan", "#7bdcb5"),
    ("vivid-green-cyan", "#00d084"),
    ("pale-cyan-blue", "#8ed1fc"),
    ("vivid-cyan-blue", "#0693e3"),
    ("vivid-purple", "#9b51e0"),
];

/// The prefix of a block-editor palette colour written as a CSS variable.
const PRESET: &str = "var(--wp--preset--color--";

/// `name` as a slug compares: lowercase, without hyphens, underscores or spaces.
fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '-' | '_' | ' '))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The one of `names` (the colours a theme declares, lowercase letters only) that
/// WordPress's colour `slug` is: the same but for case and hyphens (`vivid-red` is
/// `vividred`). A theme's names can't collide this way: each is letters only, declared
/// once.
pub fn matching_color<'n>(names: impl Iterator<Item = &'n str>, slug: &str) -> Option<&'n str> {
    let wanted = plain(slug);
    names
        .into_iter()
        .find(|n| !wanted.is_empty() && *n == wanted)
}

/// The colours one text node's words may be drawn in.
#[derive(Debug, Clone, Default)]
struct Drawn {
    /// The nearest colour around them, which plain words show.
    around: Option<Rc<str>>,
    /// The one they show as a link's words.
    link: Option<Rc<str>>,
    /// Whether they are in an `<a href>`.
    in_link: bool,
}

/// The text colour of each text node of one document, and which document it is.
#[derive(Debug, Default)]
pub(crate) struct Colors {
    /// The document's tree, by address: only compared, never read.
    tree: usize,
    by_node: HashMap<NodeId, Drawn>,
}

impl Colors {
    /// The colour the text node `node` keeps, when it is this document's. `linked`:
    /// whether its words become a link's, which don't take the colour around the link. (An
    /// `<a>` whose address can't be kept leaves plain words, in the colour around them.)
    pub(crate) fn of(&self, node: NodeRef<Node>, linked: bool) -> Option<&Rc<str>> {
        if std::ptr::from_ref(node.tree()).addr() != self.tree {
            return None;
        }
        let drawn = self.by_node.get(&node.id())?;
        let color = if linked { &drawn.link } else { &drawn.around };
        color.as_ref()
    }

    /// Whether the text node `node`'s words, a link's, show another colour than the one
    /// around the link, which converters 15 to 18 put on them.
    pub(crate) fn link_differs(&self, node: NodeRef<Node>) -> bool {
        self.of(node, false) != self.of(node, true)
    }

    /// Whether the text node `node` of this document keeps the colour it was drawn in.
    pub(crate) fn has(&self, node: NodeId) -> bool {
        self.by_node.get(&node).is_some_and(|d| {
            let color = if d.in_link { &d.link } else { &d.around };
            color.is_some()
        })
    }
}

/// A node to visit, the colours in effect around it, its block's *Link* colour (when it can
/// be kept), and whether it has a background.
type Step<'d> = (NodeRef<'d, Node>, Drawn, Option<Rc<str>>, bool);

fn address(tree: &Tree<Node>) -> usize {
    std::ptr::from_ref(tree).addr()
}

impl Converter<'_, '_> {
    /// The colour a run keeps for WordPress's palette colour `slug`: the theme's of that
    /// name, else the default palette's exact one.
    pub(crate) fn slug_color(&self, slug: &str) -> Option<String> {
        self.ctx.styles.color(slug).or_else(|| {
            WP_PALETTE
                .iter()
                .find(|(s, _)| *s == slug.to_ascii_lowercase())
                .map(|(_, hex)| (*hex).to_owned())
        })
    }

    /// The colour a run keeps for the CSS colour `value` (already lowercase).
    pub(crate) fn css_color(&self, value: &str) -> Option<String> {
        match value.strip_prefix(PRESET).and_then(|v| v.strip_suffix(')')) {
            Some(slug) => self.slug_color(slug.trim()),
            None => ferropress_core::exact_css_color(value),
        }
    }

    /// The colour each text node of `doc` keeps (see the module docs).
    pub(crate) fn text_colors(&self, doc: &Html) -> Colors {
        let mut by_node = HashMap::new();
        let mut left: Vec<Step> = vec![(*doc.root_element(), Drawn::default(), None, false)];
        while let Some((node, mut drawn, mut block_link, mut background)) = left.pop() {
            match node.value() {
                Node::Text(t) if !t.trim().is_empty() => {
                    if !background && (drawn.around.is_some() || drawn.link.is_some()) {
                        by_node.insert(node.id(), drawn);
                    }
                }
                Node::Element(e) if DROPPED.contains(&e.name()) => {}
                Node::Element(e) => {
                    let Some(el) = ElementRef::wrap(node) else {
                        continue;
                    };
                    let look = self.looks_of(el);
                    if look.set_color() {
                        let kept: Option<Rc<str>> = look.kept.as_deref().map(Rc::from);
                        drawn.around.clone_from(&kept);
                        drawn.link = kept;
                    } else if look.stops_color(el) {
                        drawn.link = block_link.clone().filter(|_| takes_link_color(el));
                        drawn.in_link = true;
                    }
                    if let Some(value) = block_link_color(el) {
                        block_link = self.css_color(&value).map(Rc::from);
                    }
                    if let Some(back) = look.background() {
                        background = !back.is_empty();
                    }
                    if e.classes().any(|c| c == "has-background") {
                        background = true;
                    }
                    left.extend(
                        node.children()
                            .rev()
                            .map(|c| (c, drawn.clone(), block_link.clone(), background)),
                    );
                }
                _ => {}
            }
        }
        Colors {
            tree: address(&doc.tree),
            by_node,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_matches_a_name_whatever_its_hyphens_and_case() {
        let names = ["accent", "vividred", "sea"];
        let find = |slug| matching_color(names.iter().copied(), slug);
        assert_eq!(find("vivid-red"), Some("vividred"));
        assert_eq!(find("Vivid-Red"), Some("vividred"));
        assert_eq!(find("vivid_red"), Some("vividred"));
        assert_eq!(find("accent"), Some("accent"));
        assert_eq!(find("pale-pink"), None);
        assert_eq!(find("-"), None);
        assert_eq!(find(""), None);
    }
}
