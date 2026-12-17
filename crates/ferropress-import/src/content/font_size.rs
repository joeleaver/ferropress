//! A paragraph's or heading's font size, mapped to a size the active theme declares
//! (`docs/design/font-sizes.md`).
//!
//! WordPress names a theme's size by its slug: the block's `fontSize` attribute and a
//! `has-<slug>-font-size` class on what it saved. A size of the same name in the active
//! theme ([`super::Styles::font_size`]) is kept; its text wears it, and so do the paragraphs a
//! sized element holds, as CSS inherits it (a heading has a size of its own, so it takes
//! only one set on itself). Anything else is reported (`font_size_dropped`), once per
//! body for each size and reason: a size the theme doesn't declare, a custom one
//! (`style.typography.fontSize`, an inline `font-size`), which is never matched to the
//! nearest declared size, and a size on something that holds none (a quote, a button, a
//! group, a few words in a paragraph).

use ego_tree::NodeRef;
use ferropress_core::{Block, BlockKind};
use scraper::{CaseSensitivity, ElementRef, Node};
use serde_json::Value;

use super::Converter;
use super::gutenberg::GBlock;
use super::html::{BREAKOUT, DROPPED, Flow};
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
}

/// The one of `names` (the sizes a theme declares) that WordPress's size `slug` is:
/// the same name, or the same but for case and hyphens, since WordPress hyphenates a
/// slug for its class (`2xl` is `has-2-xl-font-size`).
pub fn matching_size<'n>(
    names: impl Iterator<Item = &'n str> + Clone,
    slug: &str,
) -> Option<&'n str> {
    let plain = |s: &str| {
        s.chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>()
    };
    let wanted = plain(slug);
    names
        .clone()
        .find(|n| *n == slug)
        .or_else(|| names.clone().find(|n| plain(n) == wanted))
}

/// A sized element the walk is inside ([`Converter::size_in`]).
pub(crate) struct Scope {
    /// The size the flow goes back to.
    outer: Option<String>,
    /// The theme's size the element set, how WordPress wrote it, and how many blocks
    /// the flow held before it.
    set: Option<(String, Written, usize)>,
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

fn has_text(el: ElementRef) -> bool {
    el.text().any(|t| !t.trim().is_empty())
}

fn is_button(el: ElementRef) -> bool {
    let has = |class| {
        el.value()
            .has_class(class, CaseSensitivity::AsciiCaseInsensitive)
    };
    has("wp-block-button") || has("wp-block-buttons")
}

/// Whether a paragraph or heading in `blocks`, at any depth, has the size `name`.
fn worn(blocks: &[Block], name: &str) -> bool {
    blocks.iter().any(|b| {
        matches!(
            &b.kind,
            BlockKind::Paragraph { font_size: Some(s), .. }
                | BlockKind::Heading { font_size: Some(s), .. } if s == name
        ) || worn(&b.children, name)
    })
}

impl Converter<'_, '_> {
    /// Report that `size` was not kept and why, once per body for each size and reason.
    fn size_lost(&mut self, size: &Written, why: &str, detail: &str) {
        let size = match size {
            Written::Named(slug) => format!("{slug:?}"),
            Written::Custom(css) => css.clone(),
        };
        let message = format!("the font size {size} was not kept: {why}");
        if self.sizes_reported.insert(message.clone()) {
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

    /// The size a paragraph or heading block's attributes give its text: `None` when
    /// they say nothing (its saved markup may), `Some(None)` when they name a size that
    /// was not kept (and reported).
    pub(crate) fn block_size(&mut self, b: &GBlock) -> Option<Option<String>> {
        let size = Written::of_block(b)?;
        Some(self.keep_size(&size, b.opener()))
    }

    /// Report the size of a block that became nothing a size can sit on.
    pub(crate) fn block_size_lost(&mut self, b: &GBlock) {
        if let Some(size) = Written::of_block(b) {
            let what = b.name.trim_start_matches("core/");
            let why =
                format!("only a paragraph or a heading has a size, and it was set on a {what}");
            self.size_lost(&size, &why, b.opener());
        }
    }

    /// Report the size of an element that became nothing a size can sit on (a button,
    /// some words of a paragraph, a line of a quote).
    #[inline(never)]
    pub(crate) fn element_size_lost(&mut self, el: ElementRef) {
        if let Some(size) = Written::of_element(el).filter(|_| has_text(el)) {
            self.size_lost(
                &size,
                "only a whole paragraph or heading has a size, and it was set on something else",
                &opener(el),
            );
        }
    }

    /// Report the font size an element in running text sets. One that breaks out of the
    /// text is asked at block level instead ([`Self::size_in`]).
    #[inline(never)]
    pub(super) fn inline_size(&mut self, node: NodeRef<Node>) {
        if let Some(el) = ElementRef::wrap(node)
            && !BREAKOUT.contains(&el.value().name())
            && !DROPPED.contains(&el.value().name())
        {
            self.element_size_lost(el);
        }
    }

    /// The size `el` sets for its text, if it is one the theme declares; else the one
    /// it sits under, `outer` (none, when it set one that was not kept).
    pub(crate) fn size_within(&mut self, el: ElementRef, outer: Option<&str>) -> Option<String> {
        match Written::of_element(el).filter(|_| has_text(el)) {
            Some(size) => self.keep_size(&size, &opener(el)),
            None => outer.map(str::to_owned),
        }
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
            return None;
        }
        if is_button(el) {
            // Reported where the button is made.
            return None;
        }
        let Some(size) = Written::of_element(el).filter(|_| has_text(el)) else {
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
    /// takes back the size it had, and a size no block came to wear is reported.
    #[inline(never)]
    pub(crate) fn size_out(&mut self, scope: Option<Box<Scope>>, f: &mut Flow) {
        let Some(scope) = scope else { return };
        self.flush(f);
        f.size = scope.outer;
        if let Some((name, size, at)) = scope.set
            && !worn(f.out.get(at..).unwrap_or_default(), &name)
        {
            self.size_lost(
                &size,
                "only a paragraph or a heading has a size, and its text became neither",
                &scope.opener,
            );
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
