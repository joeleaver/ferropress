//! A paragraph's or heading's font size, mapped to a size the active theme declares
//! (`docs/design/font-sizes.md`).
//!
//! WordPress names a theme's size by its slug: the block's `fontSize` attribute and a
//! `has-<slug>-font-size` class on what it saved. A size of the same name in the active
//! theme ([`super::Styles::font_size`]) is kept; its text wears it, and so do the paragraphs a
//! sized element holds, as CSS inherits it (a heading has a size of its own, so it takes
//! only one set on itself). An inline element (a `<span>`) has no block to wear its size. Anything else is reported (`font_size_dropped`), once per
//! body for each size and reason: a size the theme doesn't declare, a custom one
//! (`style.typography.fontSize`, an inline `font-size`), which is never matched to the
//! nearest declared size, and a size on something that holds none (a quote, a button, a
//! group, a few words in a paragraph).
//!
//! The walk asks for the sizes it can keep ([`Converter::size_in`]); once a document is
//! walked, [`Converter::sizes_left`] reports every one nobody asked for, wherever it is.

use std::collections::{BTreeSet, HashSet};

use ego_tree::{NodeId, NodeRef};
use ferropress_core::{Block, BlockKind};
use scraper::{CaseSensitivity, ElementRef, Html, Node};
use serde_json::Value;

use super::Converter;
use super::gutenberg::GBlock;
use super::html::{DROPPED, Flow, is_inline};
use super::parse::plain_text;
use crate::report::{FONT_SIZE_DROPPED, Issue, Level};

/// A size as WordPress wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Written {
    /// A theme's size, by its slug.
    Named(String),
    /// A CSS length (`22px`).
    Custom(String),
}

impl Written {
    /// A CSS `font-size` value, or the same in a block's attributes: one that points at
    /// a theme's size (`var(--wp--preset--font-size--large)`,
    /// `var:preset|font-size|large`) is that size. `inherit` and the like set none.
    fn value(value: &str) -> Option<Self> {
        let value = value.replace("!important", "");
        let value = value.trim();
        let preset = value
            .strip_prefix("var:preset|font-size|")
            .or_else(|| {
                let inner = value.strip_prefix("var(--wp--preset--font-size--")?;
                inner.split([')', ',']).next()
            })
            .map(str::trim);
        match preset {
            Some(slug) if !slug.is_empty() => Some(Written::Named(slug.to_owned())),
            _ if value.is_empty()
                || ["inherit", "initial", "unset", "revert"]
                    .iter()
                    .any(|k| value.eq_ignore_ascii_case(k)) =>
            {
                None
            }
            _ => Some(Written::Custom(value.to_owned())),
        }
    }

    /// The size a block's attributes give it: `fontSize`, else
    /// `style.typography.fontSize`, else the `customFontSize` of old editors.
    fn of_block(b: &GBlock) -> Option<Self> {
        if let Some(slug) = b.attr_str("fontSize").filter(|s| !s.trim().is_empty()) {
            return Some(Written::Named(slug.trim().to_owned()));
        }
        let custom = b
            .attrs
            .get("style")
            .and_then(|s| s.get("typography"))
            .and_then(|t| t.get("fontSize"))
            .or_else(|| b.attrs.get("customFontSize"))?;
        match custom {
            Value::String(s) => Self::value(s),
            Value::Number(n) => Some(Written::Custom(format!("{n}px"))),
            _ => None,
        }
    }

    /// The size an element sets for its text: its `has-<slug>-font-size` class (which
    /// WordPress's stylesheet makes win over an inline size), else its inline
    /// `font-size`. `has-custom-font-size` only says there is a size.
    fn of_element(el: ElementRef) -> Option<Self> {
        let e = el.value();
        let named = e.classes().find_map(|c| {
            c.strip_prefix("has-")?
                .strip_suffix("-font-size")
                .filter(|slug| !slug.is_empty() && *slug != "custom")
        });
        if let Some(slug) = named {
            return Some(Written::Named(slug.to_owned()));
        }
        // The last declaration wins, as in CSS.
        e.attr("style")?.split(';').rev().find_map(|decl| {
            let (key, value) = decl.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("font-size")
                .then(|| Self::value(value))
        })?
    }

    /// Whether `other` is this size, as a block's attribute and its saved class write
    /// one theme size differently.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Written::Named(a), Written::Named(b)) => plain(a) == plain(b),
            _ => self == other,
        }
    }
}

/// A size's name without its case and hyphens.
fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '-' | '_' | ' '))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The one of `names` (the sizes a theme declares) that WordPress's size `slug` is:
/// the same name, or the same but for case and hyphens, since WordPress hyphenates a
/// slug for its class (`2xl` is `has-2-xl-font-size`).
pub fn matching_size<'n>(
    names: impl Iterator<Item = &'n str> + Clone,
    slug: &str,
) -> Option<&'n str> {
    let wanted = plain(slug);
    names
        .clone()
        .find(|n| *n == slug)
        .or_else(|| names.clone().find(|n| plain(n) == wanted))
}

/// The font sizes a conversion has dealt with.
#[derive(Default)]
pub(crate) struct Sizes {
    /// The reports made so far, each message once per body.
    reported: BTreeSet<String>,
    /// The sized elements asked for their size, by the document they are in
    /// ([`document`]), until [`Converter::sizes_left`] is done with it.
    asked: HashSet<(usize, NodeId)>,
}

/// Which parsed document `node` is in, among those being walked: its tree's address,
/// which stays put while the walk borrows it.
fn document(node: NodeRef<Node>) -> usize {
    std::ptr::from_ref(node.tree()) as usize
}

/// A sized element the walk is inside ([`Converter::size_in`]).
pub(crate) struct Scope {
    /// The size the flow goes back to.
    outer: Option<String>,
    /// The theme's size the element set, how WordPress wrote it, and how many blocks
    /// the flow held before it.
    set: Option<(String, Written, usize)>,
    /// The element's start tag, for a report.
    opener: String,
}

/// An element's start tag, for a report line.
fn opener(el: ElementRef) -> String {
    let mut tag = format!("<{}", el.value().name());
    for (key, value) in el.value().attrs() {
        tag.push_str(&format!(" {key}=\"{value}\""));
    }
    tag.push('>');
    tag
}

/// An element whose own text is never shown: dropped, or what media falls back to.
fn hides_text(name: &str) -> bool {
    DROPPED.contains(&name) || ["iframe", "video", "audio", "object", "embed"].contains(&name)
}

/// Whether `el` holds text the page shows.
fn has_text(el: ElementRef) -> bool {
    let mut left = vec![*el];
    while let Some(node) = left.pop() {
        match node.value() {
            Node::Text(t) if !t.trim().is_empty() => return true,
            Node::Element(e) if hides_text(e.name()) => {}
            _ => left.extend(node.children()),
        }
    }
    false
}

fn is_button(el: ElementRef) -> bool {
    let has = |class| {
        el.value()
            .has_class(class, CaseSensitivity::AsciiCaseInsensitive)
    };
    has("wp-block-button") || has("wp-block-buttons")
}

/// What the blocks made of some text under a size are.
#[derive(Default)]
struct Became {
    /// A paragraph (which wears the size, or one set on it), or a heading that wears it.
    sized: bool,
    /// A heading that does not: it takes no size from around it.
    heading: bool,
    /// Text that has no size: a quote, code, a button, a picture's caption.
    sizeless: bool,
}

impl Became {
    fn of(blocks: &[Block], name: &str) -> Self {
        let mut became = Self::default();
        became.add(blocks, name);
        became
    }

    fn add(&mut self, blocks: &[Block], name: &str) {
        for b in blocks {
            match &b.kind {
                BlockKind::Paragraph { .. } => self.sized = true,
                BlockKind::Heading { font_size, .. } if font_size.as_deref() == Some(name) => {
                    self.sized = true;
                }
                BlockKind::Heading { .. } => self.heading = true,
                BlockKind::Quote { .. } | BlockKind::Code { .. } | BlockKind::Button { .. } => {
                    self.sizeless = true;
                }
                BlockKind::Image { caption, .. } if !caption.is_empty() => self.sizeless = true,
                _ => {}
            }
            self.add(&b.children, name);
        }
    }

    /// Whether some of the text has the size nowhere.
    fn lost_some(&self) -> bool {
        self.sizeless || (self.heading && !self.sized)
    }
}

impl Converter<'_, '_> {
    /// Report that `size` was not kept and why, once per body for each size and reason.
    fn size_lost(&mut self, size: &Written, why: &str, detail: &str) {
        let size = match size {
            Written::Named(slug) => format!("{slug:?}"),
            Written::Custom(css) => css.clone(),
        };
        let message = format!("the font size {size} was not kept: {why}");
        if self.sizes.reported.insert(message.clone()) {
            self.issue(Issue::new(Level::Note, FONT_SIZE_DROPPED, message).with_detail(detail));
        }
    }

    /// The theme's size for `size`, or a report that it has none.
    fn keep_size(&mut self, size: &Written, detail: &str) -> Option<String> {
        let why = match size {
            Written::Named(slug) => match self.ctx.styles.font_size(slug) {
                Some(name) => return Some(name),
                None => "the active theme declares no size of that name",
            },
            Written::Custom(_) => {
                "it is a custom size, and Ferropress keeps only the sizes a theme names"
            }
        };
        self.size_lost(size, why, detail);
        None
    }

    /// Report `size`, kept as `name`, if some of the text it was set on, now `blocks`,
    /// did not come to wear it.
    fn size_worn(&mut self, name: &str, size: &Written, blocks: &[Block], detail: &str) {
        if Became::of(blocks, name).lost_some() {
            self.size_lost(
                size,
                "only a paragraph takes a size from around it, and some of this text became \
                 something else",
                detail,
            );
        }
    }

    /// The size a paragraph or heading block's attributes give its text: `None` when
    /// they say nothing (its saved markup may), `Some(None)` when they name a size that
    /// was not kept (and reported, if the block has any text).
    pub(crate) fn block_size(&mut self, b: &GBlock) -> Option<Option<String>> {
        let size = Written::of_block(b)?;
        Some(if plain_text(&b.html()).is_empty() {
            None
        } else {
            self.keep_size(&size, b.opener())
        })
    }

    /// Report the size `b`'s attributes gave its text, kept as `name`, if some of what
    /// the block became (`blocks`) does not wear it.
    pub(crate) fn block_size_worn(&mut self, b: &GBlock, name: &str, blocks: &[Block]) {
        if let Some(size) = Written::of_block(b) {
            self.size_worn(name, &size, blocks, b.opener());
        }
    }

    /// Report the size of a block that became nothing a size can sit on.
    pub(crate) fn block_size_lost(&mut self, b: &GBlock) {
        if let Some(size) = Written::of_block(b).filter(|_| !plain_text(&b.html()).is_empty()) {
            let what = b.name.trim_start_matches("core/");
            let why =
                format!("only a paragraph or a heading has a size, and it was set on a {what}");
            self.size_lost(&size, &why, b.opener());
        }
    }

    /// `doc` is walked: report each size set in it that nothing asked for (on a few words
    /// of a paragraph, a citation, a caption, a table's cell, a button). Not one that only
    /// repeats the size around it, or the size in the attributes of `block`, the block the
    /// document was saved by: that one is dealt with already.
    #[inline(never)]
    pub(crate) fn sizes_left(&mut self, doc: &Html, block: Option<&GBlock>) {
        let here = document(doc.tree.root());
        let block = block.and_then(Written::of_block);
        let mut left = Vec::new();
        for el in doc.root_element().descendent_elements() {
            let Some(size) = Written::of_element(el) else {
                continue;
            };
            if self.sizes.asked.contains(&(here, el.id())) || !has_text(el) {
                continue;
            }
            let mut around = el.ancestors().filter_map(ElementRef::wrap);
            if around.clone().any(|a| hides_text(a.value().name())) {
                continue;
            }
            let outer = around
                .find_map(Written::of_element)
                .or_else(|| block.clone());
            if !outer.is_some_and(|o| o.same(&size)) {
                left.push((size, opener(el)));
            }
        }
        self.sizes.asked.retain(|(doc, _)| *doc != here);
        for (size, opener) in left {
            self.size_lost(
                &size,
                "only a whole paragraph or heading has a size, and it was set on something else",
                &opener,
            );
        }
    }

    /// The size `el` sets for its text. Once asked, it is the asker's to keep or report.
    fn ask_size(&mut self, el: ElementRef) -> Option<Written> {
        let size = Written::of_element(el).filter(|_| has_text(el))?;
        self.sizes.asked.insert((document(*el), el.id()));
        Some(size)
    }

    /// Entering `node` at block level: if it sets a size, or is a heading (which takes
    /// only its own), end the text so far and take the new size. Answers what
    /// [`Self::size_out`] goes back to. Kept out of line, and its answer boxed, so the
    /// recursive walk's frame stays small.
    #[inline(never)]
    pub(crate) fn size_in(&mut self, node: NodeRef<Node>, f: &mut Flow) -> Option<Box<Scope>> {
        let el = ElementRef::wrap(node)?;
        let name = el.value().name();
        let heading = matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        if f.size_settled && (heading || name == "p") {
            // The block's attribute has said it.
            self.ask_size(el);
            return None;
        }
        if is_inline(name) || is_button(el) || hides_text(name) {
            // No block of its own to wear a size: left for `sizes_left`.
            return None;
        }
        let Some(size) = self.ask_size(el) else {
            if !heading || f.size.is_none() {
                return None;
            }
            self.flush(f);
            return Some(Box::new(Scope {
                outer: f.size.take(),
                set: None,
                opener: String::new(),
            }));
        };
        self.flush(f);
        let opener = opener(el);
        let kept = self.keep_size(&size, &opener);
        let set = kept.clone().map(|name| (name, size, f.out.len()));
        Some(Box::new(Scope {
            outer: std::mem::replace(&mut f.size, kept),
            set,
            opener,
        }))
    }

    /// Leaving the element [`Self::size_in`] entered: its text ends with it, the flow
    /// takes back the size it had, and a size some of its text does not wear is reported.
    #[inline(never)]
    pub(crate) fn size_out(&mut self, scope: Option<Box<Scope>>, f: &mut Flow) {
        let Some(scope) = scope else { return };
        self.flush(f);
        f.size = scope.outer;
        if let Some((name, size, at)) = scope.set {
            let blocks = f.out.get(at..).unwrap_or_default();
            self.size_worn(&name, &size, blocks, &scope.opener);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_matched_by_name_whatever_wordpress_did_to_its_hyphens() {
        let names = ["small", "x-large", "2xl", "xlarge"];
        let find = |slug| matching_size(names.iter().copied(), slug);
        assert_eq!(find("small"), Some("small"));
        // The exact name wins over one that is the same but for its hyphen.
        assert_eq!(find("xlarge"), Some("xlarge"));
        assert_eq!(find("x-large"), Some("x-large"));
        assert_eq!(find("2-xl"), Some("2xl"));
        assert_eq!(find("Small"), Some("small"));
        assert_eq!(find("medium"), None);
        assert_eq!(find(""), None);
    }

    #[test]
    fn a_value_that_points_at_a_themes_size_is_that_size() {
        let named = |s: &str| Some(Written::Named(s.to_owned()));
        assert_eq!(Written::value("var:preset|font-size|large"), named("large"));
        assert_eq!(
            Written::value("var(--wp--preset--font-size--x-large) !important"),
            named("x-large")
        );
        assert_eq!(
            Written::value("var(--wp--preset--font-size--small, 13px)"),
            named("small")
        );
        assert_eq!(
            Written::value(" 1.5rem"),
            Some(Written::Custom("1.5rem".to_owned()))
        );
        assert_eq!(Written::value("inherit"), None);
        assert_eq!(Written::value(""), None);
    }
}
