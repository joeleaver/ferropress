//! The colours and fonts the old site set on text, which Ferropress does not keep: reported,
//! never lost in silence (`docs/import.md`, *Inline*).
//!
//! WordPress's editors write them in several ways: the classic editor's text-colour button
//! as `<span style="color: #ff0000;">`, older content as `<font color="…" face="…" size="…">`,
//! the block editor's inline colour as `<mark class="has-inline-color has-vivid-red-color">`,
//! and a block's own colours and font as `has-<slug>-color`, `has-<slug>-background-color`
//! and `has-<slug>-font-family` classes. Each element of a document the conversion reads that
//! sets one of them for text the page shows is a *place*; an element that sets what is
//! already in effect around it is none, and neither is one whose text another element inside
//! it sets again. The places are counted per kind (text colour, background, font, size) and
//! reported once per body ([`Converter::text_look_report`]), with the values and the start
//! tag of each place, rather than once per place.
//!
//! A font size set as a CSS `font-size` or a `has-<slug>-font-size` class is accounted for by
//! [`super::font_size`]; only `<font size>`, which that doesn't read, is counted here. A
//! `core/button` block in a group of buttons has its own colours reported with the button
//! ([`super::buttons`]), so its link's are not counted again. A container block whose inner blocks are converted one by
//! one (a group, a column) saves its colours on a wrapper with no text of its own: those are
//! read from its attributes ([`Converter::container_text_look`]).

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use ego_tree::{NodeId, NodeRef};
use scraper::{ElementRef, Html, Node};

use super::Converter;
use super::buttons::STYLE_DROPPED;
use super::gutenberg::{GBlock, Inner, LINK_COLOR_ATTR, preset_as_css};
use super::html::DROPPED;
use crate::report::{Issue, Level, MAX_DETAIL_CHARS};

/// What a place sets for its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Color,
    Background,
    Font,
    Size,
}

const KINDS: [Kind; 4] = [Kind::Color, Kind::Background, Kind::Font, Kind::Size];

impl Kind {
    fn index(self) -> usize {
        self as usize
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Color => "text colour",
            Kind::Background => "background colour",
            Kind::Font => "font",
            Kind::Size => "font size",
        }
    }
}

/// The values one element sets, by [`Kind`]. `Some("")` resets to the page's default.
type Set = [Option<String>; 4];

/// What one element sets for its text: the values, and the colour a run keeps for the
/// text colour it sets ([`super::text_color`]), if it can keep one.
#[derive(Debug, Default)]
pub(crate) struct Look {
    set: Set,
    pub(crate) kept: Option<String>,
    /// Whether it asks for the colour around it (`color: inherit`).
    inherits_color: bool,
}

impl Look {
    /// Whether it sets a text colour, or resets it.
    pub(crate) fn set_color(&self) -> bool {
        self.set[Kind::Color.index()].is_some()
    }

    /// Whether the colour around `el`, which has this look, stops at it: a link is drawn in
    /// the theme's link colour, or its block's ([`block_link_color`]), not the one it would
    /// inherit, unless it asks for that one.
    pub(crate) fn stops_color(&self, el: ElementRef) -> bool {
        el.value().name() == "a" && el.value().attr("href").is_some() && !self.inherits_color
    }

    /// The background it sets: `Some("")` resets it, `None` leaves it as it is.
    pub(crate) fn background(&self) -> Option<&str> {
        self.set[Kind::Background.index()].as_deref()
    }

    fn color(&mut self, value: Option<String>, kept: impl FnOnce(&str) -> Option<String>) {
        if let Some(v) = value {
            self.kept = if v.is_empty() { None } else { kept(&v) };
            self.set[Kind::Color.index()] = Some(v);
        }
    }
}

/// What a body's text lost so far, by [`Kind`].
#[derive(Debug, Default)]
pub(crate) struct LostLooks {
    kinds: [Lost; 4],
    /// The start tag of each place, in order, once each, until there are more than the
    /// report's detail shows.
    tags: Vec<String>,
    /// The characters [`Self::tags`] fill, with a space between each.
    tags_len: usize,
}

impl LostLooks {
    /// Note the start tag of a place, unless it is noted already. The detail is cut past
    /// what a report shows, so collecting stops there: the check for a repeat stays short
    /// however many places there are.
    fn add_tag(&mut self, tag: String) {
        if self.tags_len <= MAX_DETAIL_CHARS && !self.tags.contains(&tag) {
            self.tags_len += tag.chars().count() + 1;
            self.tags.push(tag);
        }
    }
}

#[derive(Debug, Default)]
struct Lost {
    places: usize,
    values: BTreeSet<String>,
}

/// A place being walked: what it set, and whether text it governs has been seen yet.
struct Open {
    kind: Kind,
    value: String,
    tag: String,
    shown: bool,
}

/// By kind, the element that set the value in effect: its index in the walk's list.
/// Indices, not values, so a step costs the same however long the values are.
type Around = [Option<usize>; 4];

impl Converter<'_, '_> {
    /// Count the places in `doc`, a document the conversion read, that set a look its text
    /// loses. The text nodes in `kept` kept their colour ([`super::text_color`]): a colour
    /// is lost only on the rest. Nor is one from outside a link lost on the link's words,
    /// which were never drawn in it ([`Look::stops_color`]).
    pub(crate) fn text_looks(&mut self, doc: &Html, kept: &HashSet<NodeId>) {
        let mut open: Vec<Open> = Vec::new();
        // Each step carries, by kind, the value in effect and the place that set it, and the
        // block's Link colour.
        let mut left: Vec<(NodeRef<Node>, Around, Option<Rc<str>>)> =
            vec![(*doc.root_element(), Default::default(), None)];
        while let Some((node, mut around, mut block_link)) = left.pop() {
            match node.value() {
                Node::Text(t) if !t.trim().is_empty() => {
                    let colored = kept.contains(&node.id());
                    for (kind, i) in KINDS.into_iter().zip(around) {
                        if let Some(i) = i.filter(|_| !(colored && kind == Kind::Color)) {
                            open[i].shown = true;
                        }
                    }
                }
                Node::Element(e) if DROPPED.contains(&e.name()) => {}
                Node::Element(_) => {
                    let Some(el) = ElementRef::wrap(node) else {
                        continue;
                    };
                    let mut look = self.looks_of(el);
                    if look.stops_color(el) {
                        around[Kind::Color.index()] = None;
                        if !look.set_color() && takes_link_color(el) {
                            look.set[Kind::Color.index()] =
                                block_link.as_deref().map(str::to_owned);
                        }
                    }
                    if let Some(value) = block_link_color(el) {
                        block_link = Some(Rc::from(value));
                    }
                    for (kind, value) in KINDS.into_iter().zip(look.set) {
                        let Some(value) = value else { continue };
                        let now = &mut around[kind.index()];
                        if now.is_some_and(|i| open[i].value == value) {
                            continue;
                        }
                        // A value that goes back to the page's default is no place, and
                        // needs no tag.
                        let tag = if value.is_empty() {
                            String::new()
                        } else {
                            opener(el)
                        };
                        open.push(Open {
                            kind,
                            value,
                            tag,
                            shown: false,
                        });
                        *now = Some(open.len() - 1);
                    }
                    left.extend(
                        node.children()
                            .rev()
                            .map(|c| (c, around, block_link.clone())),
                    );
                }
                _ => {}
            }
        }
        for place in open.into_iter().filter(|p| p.shown && !p.value.is_empty()) {
            self.look_lost(place.kind, place.value, place.tag);
        }
    }

    /// What `el` sets for its text, by kind. The link of a `core/button` block is left
    /// out: that block's colours are reported with it.
    pub(crate) fn looks_of(&self, el: ElementRef) -> Look {
        let e = el.value();
        let mut look = Look::default();
        if self.in_button_block && e.classes().any(|c| c == "wp-block-button__link") {
            return look;
        }
        if e.name() == "font" {
            look.color(e.attr("color").and_then(css_value), |v| self.css_color(v));
            look.set[Kind::Font.index()] = e.attr("face").and_then(css_value);
            look.set[Kind::Size.index()] = e.attr("size").and_then(css_value);
        }
        if e.name() == "mark" {
            // A browser draws a `<mark>` on yellow unless it says otherwise.
            look.set[Kind::Background.index()] = Some("highlight".to_owned());
        }
        for class in e.classes() {
            match class_look(class) {
                Some((Kind::Color, slug)) => {
                    look.color(Some(slug.to_owned()), |v| self.slug_color(v));
                }
                Some((kind, slug)) => look.set[kind.index()] = Some(slug.to_owned()),
                None => {}
            }
        }
        let set = &mut look.set;
        let mut style_color = None;
        if let Some(style) = e.attr("style") {
            for decl in style.split(';') {
                let Some((key, value)) = decl.split_once(':') else {
                    continue;
                };
                let kind = match key.trim().to_ascii_lowercase().as_str() {
                    "color" => Kind::Color,
                    "background-color" | "background" => Kind::Background,
                    "font-family" => Kind::Font,
                    _ => continue,
                };
                // The last declaration wins, as in CSS; one that changes nothing doesn't.
                let value_set =
                    css_value(value).filter(|_| kind != Kind::Color || !inherits(value));
                match value_set {
                    Some(v) if kind == Kind::Background && is_transparent(&v) => {
                        set[kind.index()] = None;
                    }
                    v @ Some(_) if kind == Kind::Color => style_color = v,
                    v @ Some(_) => set[kind.index()] = v,
                    None if kind == Kind::Color => look.inherits_color = inherits(value),
                    None => {}
                }
            }
        }
        look.color(style_color, |v| self.css_color(v));
        look
    }

    /// Count a container block's own text colour and font, from its attributes: what it
    /// saved is a wrapper around its inner blocks, with no text of its own. So is its *Link*
    /// colour, when it holds a link and the colour is another than its text's.
    pub(crate) fn container_text_look(&mut self, b: &GBlock) {
        let style = b.attrs.get("style");
        let at = |path: &[&str]| {
            path.iter()
                .try_fold(style?, |v, k| v.get(k))
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty())
                .map(str::to_owned)
        };
        let color = b
            .attr_str("textColor")
            .map(str::to_owned)
            .or_else(|| at(&["color", "text"]));
        let font = b
            .attr_str("fontFamily")
            .map(str::to_owned)
            .or_else(|| at(&["typography", "fontFamily"]));
        let text = [
            color.as_deref().map(preset_as_css),
            b.attr_str("textColor")
                .map(|slug| preset_as_css(&format!("var:preset|color|{slug}"))),
        ];
        let link = b
            .link_color()
            .filter(|l| !text.iter().flatten().any(|t| t == l) && holds_link(b));
        for (kind, value) in [
            (Kind::Color, color),
            (Kind::Color, link),
            (Kind::Font, font),
        ] {
            if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
                self.look_lost(kind, value.trim().to_owned(), b.opener().to_owned());
            }
        }
    }

    fn look_lost(&mut self, kind: Kind, value: String, tag: String) {
        let lost = &mut self.lost_looks.kinds[kind.index()];
        lost.places += 1;
        lost.values.insert(value);
        self.lost_looks.add_tag(tag);
    }

    /// Report what the body's text lost, in one note.
    pub(crate) fn text_look_report(&mut self) {
        let lost = std::mem::take(&mut self.lost_looks);
        let parts: Vec<String> = KINDS
            .iter()
            .zip(&lost.kinds)
            .filter(|(_, l)| l.places > 0)
            .map(|(kind, l)| {
                let places = match l.places {
                    1 => "1 place".to_owned(),
                    n => format!("{n} places"),
                };
                let values = shown_values(&l.values);
                format!("{} in {places} ({values})", kind.name())
            })
            .collect();
        if parts.is_empty() {
            return;
        }
        let message = format!(
            "colours and fonts set on text were not kept, and the theme's show instead: {}",
            parts.join("; ")
        );
        self.issue(
            Issue::new(Level::Note, STYLE_DROPPED, message).with_detail(lost.tags.join(" ")),
        );
    }
}

/// The most values a kind lists in the note, and the most characters of each.
const VALUES_SHOWN: usize = 6;
const VALUE_CHARS: usize = 40;

/// `values` as the note lists them: the first [`VALUES_SHOWN`], each cut to
/// [`VALUE_CHARS`] characters, then how many more there are.
fn shown_values(values: &BTreeSet<String>) -> String {
    let mut shown: Vec<String> = values
        .iter()
        .take(VALUES_SHOWN)
        .map(|v| {
            if v.chars().count() <= VALUE_CHARS {
                v.clone()
            } else {
                v.chars().take(VALUE_CHARS).chain(['…']).collect()
            }
        })
        .collect();
    if values.len() > VALUES_SHOWN {
        shown.push(format!("and {} more", values.len() - VALUES_SHOWN));
    }
    shown.join(", ")
}

/// What a WordPress class sets, and the slug it names: `has-vivid-red-color`,
/// `has-pale-background-color`, `has-serif-font-family`. The classes that only say there is
/// a colour (`has-text-color`, `has-background`, `has-inline-color`, `has-link-color`) set
/// nothing.
fn class_look(class: &str) -> Option<(Kind, &str)> {
    let name = class.strip_prefix("has-")?;
    let (kind, slug) = if let Some(slug) = name.strip_suffix("-background-color") {
        (Kind::Background, slug)
    } else if let Some(slug) = name.strip_suffix("-font-family") {
        (Kind::Font, slug)
    } else {
        (Kind::Color, name.strip_suffix("-color")?)
    };
    if kind == Kind::Color
        && (matches!(slug, "text" | "inline" | "link" | "background" | "border")
            || slug.ends_with("-border"))
    {
        return None;
    }
    (!slug.is_empty()).then_some((kind, slug))
}

/// A CSS value as the report shows it: trimmed, lowercase, without `!important`. `None` for
/// one that changes nothing (`inherit`, `currentcolor`, empty); `Some("")` for one that goes
/// back to the page's default (`initial`, `unset`, `revert`).
fn css_value(value: &str) -> Option<String> {
    let value = value.to_ascii_lowercase().replace("!important", "");
    let value = value.trim();
    match value {
        "" | "inherit" | "currentcolor" => None,
        "initial" | "unset" | "revert" | "revert-layer" => Some(String::new()),
        v => Some(v.to_owned()),
    }
}

/// The *Link* colour of the block whose element `el` is
/// ([`GBlock::html_with_link_colors`]).
pub(super) fn block_link_color(el: ElementRef) -> Option<String> {
    el.value().attr(LINK_COLOR_ATTR).and_then(css_value)
}

/// Whether the link `el` is drawn in its block's *Link* colour: WordPress's rule for that
/// colour leaves out links that are buttons.
pub(super) fn takes_link_color(el: ElementRef) -> bool {
    !el.value()
        .classes()
        .any(|c| matches!(c, "wp-element-button" | "wp-block-button__link"))
}

/// Whether the HTML in `b`, at any depth, has a link.
fn holds_link(b: &GBlock) -> bool {
    b.inner.iter().any(|piece| match piece {
        Inner::Html(h) => h.contains("<a ") || h.contains("<A "),
        Inner::Block(inner) => holds_link(inner),
    })
}

/// Whether a CSS colour is the one around the element (`unset` is `inherit` for a colour).
fn inherits(value: &str) -> bool {
    let value = value.to_ascii_lowercase().replace("!important", "");
    matches!(value.trim(), "inherit" | "currentcolor" | "unset")
}

/// Whether a background colour draws nothing: the block editor writes
/// `background-color:rgba(0, 0, 0, 0)` on every inline colour it makes.
fn is_transparent(value: &str) -> bool {
    let compact: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    compact.is_empty()
        || compact == "transparent"
        || compact == "none"
        || ((compact.starts_with("rgba(") || compact.starts_with("hsla("))
            && compact.ends_with(",0)"))
        || compact.ends_with("/0)")
        || (compact.starts_with('#') && compact.len() == 9 && compact.ends_with("00"))
}

/// An element's start tag, for the report.
fn opener(el: ElementRef) -> String {
    let mut tag = format!("<{}", el.value().name());
    for (key, value) in el.value().attrs().filter(|(k, _)| *k != LINK_COLOR_ATTR) {
        tag.push_str(&format!(" {key}=\"{value}\""));
    }
    tag.push('>');
    tag
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_names_what_it_sets() {
        assert_eq!(
            class_look("has-vivid-red-color"),
            Some((Kind::Color, "vivid-red"))
        );
        assert_eq!(
            class_look("has-pale-pink-background-color"),
            Some((Kind::Background, "pale-pink"))
        );
        assert_eq!(
            class_look("has-serif-font-family"),
            Some((Kind::Font, "serif"))
        );
        for none in [
            "has-text-color",
            "has-inline-color",
            "has-background",
            "has-link-color",
            "has-border-color",
            "has-red-border-color",
            "has-large-font-size",
            "wp-block-paragraph",
        ] {
            assert_eq!(class_look(none), None, "{none}");
        }
    }

    #[test]
    fn a_background_that_draws_nothing_is_none() {
        for clear in [
            "rgba(0, 0, 0, 0)",
            "transparent",
            "hsla(0,0%,0%,0)",
            "#ffffff00",
            "rgb(0 0 0 / 0)",
        ] {
            assert!(is_transparent(clear), "{clear}");
        }
        for drawn in ["#ffff00", "rgba(0,0,0,0.5)", "yellow", "rgb(10, 20, 30)"] {
            assert!(!is_transparent(drawn), "{drawn}");
        }
    }

    #[test]
    fn a_value_that_changes_nothing_is_none() {
        assert_eq!(css_value(" #FF0000 !important"), Some("#ff0000".to_owned()));
        assert_eq!(css_value("inherit"), None);
        assert_eq!(css_value("currentColor"), None);
        assert_eq!(css_value("initial"), Some(String::new()));
    }

    #[test]
    fn start_tags_are_collected_once_each_and_only_while_the_detail_shows_them() {
        let mut looks = LostLooks::default();
        looks.add_tag("<p>".to_owned());
        looks.add_tag("<p>".to_owned());
        assert_eq!(looks.tags, ["<p>"]);
        for i in 0..10_000 {
            looks.add_tag(format!("<span class=\"c{i}\">"));
        }
        // Collecting stops at the first tag past the detail's length.
        let shown: usize = looks.tags.iter().map(|t| t.chars().count() + 1).sum();
        assert_eq!(shown, looks.tags_len);
        assert!(looks.tags_len > MAX_DETAIL_CHARS, "{}", looks.tags_len);
        let last = looks.tags.last().map_or(0, |t| t.chars().count() + 1);
        assert!(
            looks.tags_len - last <= MAX_DETAIL_CHARS,
            "{}",
            looks.tags_len
        );
        assert!(looks.tags.len() < 40, "{}", looks.tags.len());
    }
}
