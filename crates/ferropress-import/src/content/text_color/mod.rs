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
//! The colour in effect is the nearest one around the words, as in CSS. A link is the
//! exception, also as in CSS: a rule for links beats a colour a link would inherit. So a
//! link is drawn in the first of these that there is ([`At::enter`]):
//!
//! 1. a colour set on the `<a>` itself (one set inside it is nearer to the words);
//! 2. the *Link* colour of the nearest block around it that sets one ([`block_link`]);
//! 3. the theme's link colour, which the import neither knows nor keeps.
//!
//! In the first two a value may be no colour ([`Setting`]): `inherit`, `currentcolor` and
//! `unset` all mean, for `color`, the colour of the link's parent, so the link shows the one
//! around it; `initial` and `revert` are the browser's own colour, which no run can hold.
//!
//! A colour the words were drawn in stays on them when their link does not (an unsafe
//! address, a link around whole blocks). Only words drawn in the theme's link colour have
//! nothing to keep then, and take the colour around the link, as the plain words they are.
//!
//! A colour is not kept where a real background is in effect, on the element or around it up
//! to the block (any colour but a transparent one, a highlight, a gradient): the two were
//! chosen together, and the theme draws no background. A colour that can't be kept (a palette
//! slug of the old theme's own, a `var(…)`) is reported with the others
//! ([`super::text_look`]).
//!
//! [`Converter::text_colors`] works out, for each text node of a document, the colour its
//! words were drawn in, before the document is converted. The conversion takes it for the
//! runs ([`Colors::take`]), and once it is known which words are in runs
//! ([`super::font_size::worn`]), [`Colors::lost`] says which lost theirs.

mod block_link;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use ego_tree::{NodeId, NodeRef, Tree};
use scraper::{ElementRef, Html, Node};

use super::Converter;
use super::html::DROPPED;
use super::text_look::{Look, css_text};
use block_link::LINK_COLOR_ATTR;
pub(crate) use block_link::{Outside, without_link_colors};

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

/// A colour something was drawn in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Color {
    /// As a report shows it: a palette colour's slug, else the CSS.
    shown: String,
    /// The one a run keeps for it, if it can keep one.
    kept: Option<Rc<str>>,
    /// Whether it is the browser's own (`initial`): what words with no colour show, except a
    /// link's, which show the theme's link colour.
    browsers: bool,
}

impl Color {
    fn new(shown: &str, kept: Option<String>) -> Self {
        Color {
            shown: shown.to_owned(),
            kept: kept.map(Rc::from),
            browsers: false,
        }
    }

    pub(super) fn shown(&self) -> &str {
        &self.shown
    }

    /// It, where it can't be kept.
    fn unkept(self) -> Self {
        Color { kept: None, ..self }
    }
}

/// What a value of `color` does.
#[derive(Debug, Clone)]
pub(crate) enum Setting {
    /// The colour around the element: `inherit`, `currentcolor`, `unset`.
    Around,
    Color(Rc<Color>),
}

/// Where a colour was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    /// On this element; a *Link* colour, on its block's.
    At(NodeId),
    /// By the block the document is a piece of ([`Outside`]).
    Outside,
}

/// The colours in effect at a point of a document.
#[derive(Debug, Clone, Default)]
struct At {
    /// The nearest colour set around it.
    color: Option<(Rc<Color>, Place)>,
    /// Whether a link drawn in the theme's colour is nearer than that.
    theme_link: bool,
    /// The *Link* colour in effect.
    block_link: Option<(Setting, Place)>,
    /// Whether it is on a real background.
    background: bool,
    /// The colour converters 15 to 18 kept here.
    before: Option<Rc<str>>,
}

impl At {
    /// Go into `el`, which sets `look`: the one place that decides what a link is drawn in.
    fn enter(&mut self, el: ElementRef, look: &Look) {
        let e = el.value();
        let is_a = e.name() == "a";
        // WordPress's rule for a *Link* colour leaves out links that are buttons.
        let button = || {
            e.classes()
                .any(|c| matches!(c, "wp-element-button" | "wp-block-button__link"))
        };
        let own = look.color.clone().map(|s| (s, Place::At(el.id())));
        match own.or_else(|| self.block_link.clone().filter(|_| is_a && !button())) {
            Some((Setting::Color(color), place)) => {
                // Setting what is in effect already is no place of its own.
                if self.theme_link || self.color.as_ref().is_none_or(|(c, _)| *c != color) {
                    self.color = Some((color, place));
                }
                self.theme_link = false;
            }
            Some((Setting::Around, _)) => {}
            None => self.theme_link |= is_a && e.attr("href").is_some(),
        }
        if let Some(before) = &look.before {
            self.before.clone_from(before);
        }
        if let Some(back) = look.background() {
            self.background = !back.is_empty();
        }
        if e.classes().any(|c| c == "has-background") {
            self.background = true;
        }
    }
}

/// What a text node's words were drawn in, and what became of that.
#[derive(Debug)]
struct Drawn {
    at: At,
    /// Whether they became a link's words.
    linked: bool,
    /// Whether they took another colour than converters 15 to 18 gave them.
    moved: bool,
}

/// The text colour of each text node of one document, and which document it is.
#[derive(Debug, Default)]
pub(crate) struct Colors {
    /// The document's tree, by address: only compared, never read.
    tree: usize,
    by_node: HashMap<NodeId, Drawn>,
}

impl Colors {
    /// The colour for the words of the text node `node`, when it is this document's, as they
    /// go into a run: a link's (`linked`) or not.
    pub(crate) fn take(&mut self, node: NodeRef<Node>, linked: bool) -> Option<Rc<str>> {
        if address(node.tree()) != self.tree {
            return None;
        }
        let drawn = self.by_node.get_mut(&node.id())?;
        let at = &drawn.at;
        let kept = at.color.as_ref().and_then(|(c, _)| c.kept.clone());
        let color = kept.filter(|_| !at.background && !(at.theme_link && linked));
        let before = at.before.as_ref().filter(|_| !at.background);
        drawn.moved = color.as_ref() != before;
        drawn.linked = linked;
        color
    }

    /// The colour the words of the text node `node` were drawn in and don't show now, and
    /// where it was set: the one place that decides that a colour was lost. `in_runs`: the
    /// text nodes whose words are in a block's runs, so show the colour they took.
    pub(crate) fn lost(
        &self,
        node: NodeId,
        in_runs: &HashSet<NodeId>,
    ) -> Option<(&Rc<Color>, Place)> {
        let Drawn { at, linked, .. } = self.by_node.get(&node)?;
        // Words in the theme's link colour were never drawn in the one around the link.
        let (color, place) = at.color.as_ref().filter(|_| !at.theme_link)?;
        let shows = in_runs.contains(&node) && !at.background && color.kept.is_some();
        let lost = if color.browsers { *linked } else { !shows };
        lost.then_some((color, *place))
    }

    /// Whether some of the words in `in_runs` took another colour than converters 15 to 18
    /// gave them.
    pub(crate) fn moved(&self, in_runs: &HashSet<NodeId>) -> bool {
        self.by_node
            .iter()
            .any(|(n, d)| d.moved && in_runs.contains(n))
    }
}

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

    /// What the CSS `value` of `color` does, on a link (`on_link`) or another element; `None`
    /// when there is none.
    pub(crate) fn setting(&self, value: &str, on_link: bool) -> Option<Setting> {
        let value = css_text(value);
        let color = match value.as_str() {
            "" => return None,
            "inherit" | "currentcolor" | "unset" => return Some(Setting::Around),
            // Without the page's own rules, a browser colours a link and nothing else.
            "revert" | "revert-layer" if !on_link => return Some(Setting::Around),
            "initial" | "revert" | "revert-layer" => Color {
                browsers: true,
                ..Color::new(&value, None)
            },
            v => {
                let slug = v.strip_prefix(PRESET).and_then(|v| v.strip_suffix(')'));
                Color::new(slug.map_or(v, str::trim), self.css_color(v))
            }
        };
        Some(Setting::Color(color.into()))
    }

    /// The palette colour `slug`, set by a class.
    pub(crate) fn slug_setting(&self, slug: &str) -> Setting {
        Setting::Color(Color::new(slug, self.slug_color(slug)).into())
    }

    /// The colour each text node of `doc` is drawn in (see the module docs).
    pub(crate) fn text_colors(&self, doc: &Html) -> Colors {
        let mut by_node = HashMap::new();
        let link = self.outside.link.clone();
        let outside = At {
            block_link: link.map(|s| (s, Place::Outside)),
            ..At::default()
        };
        let mut left: Vec<(NodeRef<Node>, At)> = vec![(*doc.root_element(), outside)];
        while let Some((node, mut at)) = left.pop() {
            match node.value() {
                Node::Text(t) if !t.trim().is_empty() => {
                    if at.color.is_some() || at.before.is_some() {
                        let drawn = Drawn {
                            at,
                            linked: false,
                            moved: false,
                        };
                        by_node.insert(node.id(), drawn);
                    }
                }
                Node::Element(e) if DROPPED.contains(&e.name()) => {}
                Node::Element(e) => {
                    let Some(el) = ElementRef::wrap(node) else {
                        continue;
                    };
                    at.enter(el, &self.looks_of(el));
                    // For the links in it, so not for one that it is.
                    if let Some(link) = e.attr(LINK_COLOR_ATTR).and_then(|v| self.setting(v, true))
                    {
                        at.block_link = Some((link, Place::At(node.id())));
                    }
                    left.extend(node.children().rev().map(|c| (c, at.clone())));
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
