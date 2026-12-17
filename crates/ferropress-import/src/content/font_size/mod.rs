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

use scraper::{ElementRef, Html, Node};
use serde_json::Value;

use super::bound;
use super::gutenberg::{GBlock, Inner};

pub(crate) mod worn;

/// Where [`saved_html`] writes the size a nested block's attributes give it.
pub(super) const SIZE_ATTR: &str = "data-fp-font-size";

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
        // The last declaration wins, as in CSS.
        let inline = e.attr("style").and_then(|style| {
            style.split(';').rev().find_map(|decl| {
                let (key, value) = decl.split_once(':')?;
                key.trim()
                    .eq_ignore_ascii_case("font-size")
                    .then(|| Self::value(value))
            })
        });
        match inline {
            Some(size) => size,
            None => Self::value(e.attr(SIZE_ATTR)?),
        }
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
/// block's attributes are lost that way, so the size they give is written where the walk
/// finds it, if the markup doesn't say one there (it normally has a class too): on the element the inner block
/// saved, or on a `<div>` around what it saved when that is not one element of its own.
pub(crate) fn saved_html(b: &GBlock) -> String {
    let mut out = String::new();
    for piece in &b.inner {
        match piece {
            Inner::Html(html) => out.push_str(html),
            Inner::Block(inner) => {
                let html = saved_html(inner);
                match Written::of_attributes(inner) {
                    Some(size) => push_sized(&html, &size, own_element(inner, &html), &mut out),
                    None => out.push_str(&html),
                }
            }
        }
    }
    out
}

/// `html` with `size` on it: as an attribute at `at`, in a start tag, or else on a wrapper.
fn push_sized(html: &str, size: &Written, at: Option<usize>, out: &mut String) {
    let value = match size {
        Written::Named(slug) => format!("var:preset|font-size|{slug}"),
        Written::Custom(css) => css.clone(),
    };
    let value = value.replace('&', "&amp;").replace('"', "&quot;");
    let attr = format!(" {SIZE_ATTR}=\"{value}\"");
    match at {
        Some(at) => out.extend([&html[..at], &attr, &html[at..]]),
        None => out.extend(["<div", &attr, ">", html, "</div>"]),
    }
}

/// Where an attribute goes in the start tag of the element `b` saved, if its HTML (`html`)
/// is that one element, written by the block itself and not by a block in it.
fn own_element(b: &GBlock, html: &str) -> Option<usize> {
    let Some(Inner::Html(first)) = b.inner.first() else {
        return None;
    };
    let mut at = 0;
    loop {
        at += first[at..].len() - first[at..].trim_start().len();
        match first[at..].strip_prefix("<!--") {
            Some(comment) => at = first.len() - comment.len() + comment.find("-->")? + 3,
            None => break,
        }
    }
    let name = first[at..]
        .strip_prefix('<')
        .filter(|n| n.starts_with(|c: char| c.is_ascii_alphabetic()))?;
    let end = name.find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))?;
    if !bound::within_limit(html) {
        // Kept as plain text: its elements are not read.
        return None;
    }
    let doc = Html::parse_fragment(html);
    let mut shown = doc.root_element().children().filter(|n| match n.value() {
        Node::Text(t) => !t.trim().is_empty(),
        Node::Element(_) => true,
        _ => false,
    });
    let one = shown.next().is_some_and(|n| n.value().is_element()) && shown.next().is_none();
    one.then_some(at + 1 + end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::gutenberg;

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
    fn an_inner_blocks_size_is_written_without_changing_what_it_saved() {
        let saved = |inner: &str| {
            let body = [
                "<!-- wp:a -->[<!-- wp:b {\"fontSize\":\"large\"} -->",
                inner,
                "<!-- /wp:b -->]<!-- /wp:a -->",
            ];
            saved_html(&gutenberg::parse(&body.concat())[0])
        };
        let at = " data-fp-font-size=\"var:preset|font-size|large\"";
        assert_eq!(saved("<p>x</p>"), format!("[<p{at}>x</p>]"));
        assert_eq!(
            saved("\n<my-card>x</my-card>\n"),
            format!("[\n<my-card{at}>x</my-card>\n]")
        );
        assert_eq!(
            saved("<!-- <p> --><p>x</p>"),
            format!("[<!-- <p> --><p{at}>x</p>]")
        );
        for whole in [
            "Plain words",
            "x < y",
            "<h2>T</h2><p>x</p>",
            "\n<!-- wp:c --><p>x</p><!-- /wp:c -->\n",
        ] {
            let html = whole
                .replace("<!-- wp:c -->", "")
                .replace("<!-- /wp:c -->", "");
            assert_eq!(saved(whole), format!("[<div{at}>{html}</div>]"));
        }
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
