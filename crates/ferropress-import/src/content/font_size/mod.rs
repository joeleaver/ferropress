//! A paragraph's or heading's font size, mapped to a size the active theme declares
//! (`docs/design/font-sizes.md`).
//!
//! WordPress names a theme's size by its slug: the block's `fontSize` attribute and a
//! `has-<slug>-font-size` class on what it saved. A size of the same name in the active
//! theme ([`super::Styles::font_size`]) is kept: its paragraph or heading wears it, and so
//! do the paragraphs a sized element holds, as CSS inherits it (a heading has a size of its
//! own, so it takes only one set on itself). Every other size on text the page shows is
//! reported (`font_size_dropped`), once per body for each size and reason: a size the theme
//! doesn't declare, a custom one (`style.typography.fontSize`, an inline `font-size`), which
//! is never matched to the nearest declared size, and a size on text that became something
//! without one (a quote, a button, a caption, a few words of a paragraph).
//!
//! This module reads the sizes WordPress wrote; [`worn`] keeps the account of which text
//! came to wear its size.

use scraper::{ElementRef, Html};
use serde_json::Value;

use super::gutenberg::{GBlock, Inner};

pub(crate) mod worn;

/// Where [`saved_html`] writes the size a nested block has only in its attributes.
const SIZE_ATTR: &str = "data-fp-font-size";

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

    /// The size a block gives its text: its attributes' ([`Self::of_attributes`]), else,
    /// for a block whose inner blocks are converted one by one, the one on the element
    /// it wraps them in.
    fn of_block(b: &GBlock) -> Option<Self> {
        Self::of_attributes(b).or_else(|| {
            b.blocks().next()?;
            Self::of_wrapper(b)
        })
    }

    /// `fontSize`, else `style.typography.fontSize`, else the `customFontSize` of old
    /// editors.
    fn of_attributes(b: &GBlock) -> Option<Self> {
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

    /// The size on the element a block's saved HTML opens with.
    fn of_wrapper(b: &GBlock) -> Option<Self> {
        let Some(Inner::Html(html)) = b.inner.first() else {
            return None;
        };
        let tag = &html[..=html.find('>')?];
        if !tag.contains("font-size") {
            return None;
        }
        let doc = Html::parse_fragment(tag);
        Self::of_element(doc.root_element().child_elements().next()?)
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
        if let Some(value) = e.attr(SIZE_ATTR) {
            return Self::value(value);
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

/// A block's saved HTML ([`GBlock::html`]), for a block converted from it whole. An inner
/// block's attributes are lost that way, so a size only they give (its markup normally has
/// it as a class too) is written on its element, where the walk finds it.
pub(crate) fn saved_html(b: &GBlock) -> String {
    let mut out = String::new();
    push_saved(b, None, &mut out);
    out
}

fn push_saved(b: &GBlock, mut unsaid: Option<Written>, out: &mut String) {
    for piece in &b.inner {
        match piece {
            Inner::Html(html) => {
                let tag = html.find('<').map(|lt| {
                    let name = &html[lt + 1..];
                    lt + 1
                        + name
                            .find(|c: char| !c.is_ascii_alphanumeric())
                            .unwrap_or(name.len())
                });
                match (unsaid.take(), tag) {
                    (Some(size), Some(after_name)) => {
                        out.push_str(&html[..after_name]);
                        let value = match size {
                            Written::Named(slug) => format!("var:preset|font-size|{slug}"),
                            Written::Custom(css) => css,
                        };
                        let value = value.replace('&', "&amp;").replace('"', "&quot;");
                        out.push_str(&format!(" {SIZE_ATTR}=\"{value}\""));
                        out.push_str(&html[after_name..]);
                    }
                    _ => out.push_str(html),
                }
            }
            Inner::Block(inner) => {
                let unsaid =
                    Written::of_attributes(inner).filter(|_| Written::of_wrapper(inner).is_none());
                push_saved(inner, unsaid, out);
            }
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
