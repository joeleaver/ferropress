//! Parsing HTML with its nesting bounded.
//!
//! The HTML parser's tree builder checks the stack of open elements as it inserts
//! each one, so markup nested hundreds of thousands deep costs time that grows with
//! the square of its depth: a one-megabyte body of `<div>`s never finishes. No real
//! post nests anywhere near [`MAX_HTML_DEPTH`], so before parsing, a linear pass
//! removes the tags (never the text) nested deeper than that, and the converter
//! reports it.

use scraper::Html;

use super::{Converter, MAX_NESTING};

/// How deep tags may nest before the ones deeper are removed.
pub(crate) const MAX_HTML_DEPTH: usize = MAX_NESTING;

/// Elements that never hold content, and those a following sibling closes without
/// an end tag (`<p>`, `<li>`…): neither deepens the nesting, so classic content
/// with many unclosed paragraphs is not mistaken for deep markup.
const FLAT: [&str; 27] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr", "param", "keygen", "p", "li", "dt", "dd", "option", "optgroup", "tr", "td", "th",
    "thead", "tbody", "tfoot",
];

/// `html` with every tag nested deeper than `max` removed, or `None` when nothing
/// nests that deep. Linear in the length of `html`.
pub(crate) fn flatten_deep(html: &str, max: usize) -> Option<String> {
    let mut out = String::new();
    let mut copied = 0;
    let mut depth = 0usize;
    let mut changed = false;
    let mut i = 0;
    while let Some(rel) = html[i..].find('<') {
        let start = i + rel;
        let rest = &html[start..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(html.len(), |e| start + e + 3);
            continue;
        }
        let closing = rest.starts_with("</");
        let name_at = if closing { 2 } else { 1 };
        let name: String = rest[name_at..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            i = start + 1;
            continue;
        }
        let end = tag_end(html, start);
        let self_closing = html[..end].ends_with("/>");
        let drop = if FLAT.contains(&name.as_str()) || (self_closing && !closing) {
            false
        } else if closing {
            let deep = depth > max;
            depth = depth.saturating_sub(1);
            deep
        } else {
            depth += 1;
            depth > max
        };
        if drop {
            out.push_str(&html[copied..start]);
            copied = end;
            changed = true;
        }
        i = end;
    }
    changed.then(|| {
        out.push_str(&html[copied..]);
        out
    })
}

/// Just after the `>` that ends the tag at `start` (quoted attribute values may
/// hold `>`); the end of the text when there is none.
fn tag_end(html: &str, start: usize) -> usize {
    let mut quote = None;
    for (i, c) in html[start..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return start + i + 1,
            _ => {}
        }
    }
    html.len()
}

/// Parse a fragment with its nesting bounded (no report).
pub(crate) fn parse_bounded(html: &str) -> (Html, bool) {
    match flatten_deep(html, MAX_HTML_DEPTH) {
        Some(flat) => (Html::parse_fragment(&flat), true),
        None => (Html::parse_fragment(html), false),
    }
}

impl Converter<'_, '_> {
    /// Parse a fragment with its nesting bounded, reporting when that removed tags.
    pub(crate) fn parse_html(&mut self, html: &str) -> Html {
        let (doc, flattened) = parse_bounded(html);
        if flattened {
            self.report_too_deep();
        }
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tags_past_the_limit_go() {
        assert_eq!(flatten_deep("<div><p>a<p>b</div>", 1), None);
        assert_eq!(
            flatten_deep("<div><span><em>x</em></span></div>", 2).as_deref(),
            Some("<div><span>x</span></div>")
        );
        assert_eq!(
            flatten_deep("<div><div title='a>b'><b>x</b></div></div>", 2).as_deref(),
            Some("<div><div title='a>b'>x</div></div>")
        );
        assert_eq!(flatten_deep("<div><img src=x><br/>1 < 2</div>", 1), None);
    }

    #[test]
    fn deep_markup_is_linear() {
        let deep = "<div>".repeat(200_000) + "text";
        let started = std::time::Instant::now();
        let (doc, flattened) = parse_bounded(&deep);
        assert!(flattened);
        assert!(doc.root_element().text().any(|t| t.contains("text")));
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }
}
