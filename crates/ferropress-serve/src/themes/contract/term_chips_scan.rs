//! The static half of [`Check::TermChips`] for a theme declaring `[listing] terms = false`:
//! whether `home.html`, or a template it reaches through a literal `{% include %}`,
//! `{% import %}` or `{% from … import %}`, names `terms` anywhere in its template code.
//!
//! `home.html`'s context has no `terms` of its own (only its rows do, as `posts[].terms`), so
//! any mention there reads a row's terms, whichever branch it sits in. That is what the render
//! comparison cannot see: a branch no probe shape takes (an option that defaults off, a row
//! count past every probe). A mention is the identifier `terms` outside a string, or a string
//! that is exactly `terms` (`post["terms"]`, `attr("terms")`), inside a `{{ … }}` or
//! `{% … %}` tag; comments and the HTML around tags are not template code.
//!
//! `{% extends %}` is not followed: `base.html` also renders the single page, whose context
//! does have `terms`, and reading them there is the single page's business.

use std::collections::BTreeSet;

/// One mention of `terms`: the template and the 1-based line it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mention {
    pub(super) template: String,
    pub(super) line: usize,
}

/// The first mention of `terms` in `root` and in each template it reaches through literal
/// includes and imports, in the order reached. `templates` is the theme's
/// `(name, source)` list; a name it does not hold is skipped (the render reports that).
pub(super) fn terms_mentions(templates: &[(String, String)], root: &str) -> Vec<Mention> {
    let mut seen = BTreeSet::from([root.to_owned()]);
    let mut queue = vec![root.to_owned()];
    let mut mentions = Vec::new();
    while let Some(name) = queue.pop() {
        let Some((_, source)) = templates.iter().find(|(n, _)| *n == name) else {
            continue;
        };
        let scan = scan(source);
        if let Some(offset) = scan.terms_at {
            mentions.push(Mention {
                template: name.clone(),
                line: source[..offset].matches('\n').count() + 1,
            });
        }
        for reached in scan.reaches {
            if seen.insert(reached.clone()) {
                queue.push(reached);
            }
        }
    }
    mentions
}

/// What one template's code says.
#[derive(Debug, Default)]
struct Scan {
    /// The byte offset of its first mention of `terms`.
    terms_at: Option<usize>,
    /// The template names its include / import / from tags name as string literals.
    reaches: Vec<String>,
}

/// Scan `source`'s tags.
fn scan(source: &str) -> Scan {
    let bytes = source.as_bytes();
    let mut out = Scan::default();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let close: &[u8] = match bytes[i + 1] {
            b'#' => {
                // A comment: skip to its end (an unclosed one runs to the end).
                i = find(bytes, i + 2, b"#}").map_or(bytes.len(), |end| end + 2);
                continue;
            }
            b'{' => b"}}",
            b'%' => b"%}",
            _ => {
                i += 1;
                continue;
            }
        };
        i = scan_tag(source, i + 2, close, bytes[i + 1] == b'%', &mut out);
    }
    out
}

/// Scan one tag's code from `start` to its `close`, outside strings; returns the offset past
/// the close (or the end).
fn scan_tag(source: &str, start: usize, close: &[u8], statement: bool, out: &mut Scan) -> usize {
    let bytes = source.as_bytes();
    let mut i = start;
    let mut first_word: Option<&str> = None;
    let mut strings = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if bytes[i..].starts_with(close) {
            i += close.len();
            break;
        }
        if b == b'"' || b == b'\'' {
            let content_start = i + 1;
            let mut j = content_start;
            while j < bytes.len() && bytes[j] != b {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            let content = &source[content_start..j.min(bytes.len())];
            if content == "terms" {
                out.terms_at.get_or_insert(i);
            }
            strings.push(content.to_owned());
            i = (j + 1).min(bytes.len());
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let word_start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &source[word_start..i];
            if word == "terms" {
                out.terms_at.get_or_insert(word_start);
            }
            first_word.get_or_insert(word);
            continue;
        }
        if b.is_ascii_digit() {
            // A number's digits (and a following identifier-like suffix) are not a word.
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    if statement && matches!(first_word, Some("include" | "import" | "from")) {
        out.reaches.extend(strings);
    }
    i
}

/// The offset of `needle` in `bytes` at or after `from`.
fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| from + p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mentions(templates: &[(&str, &str)]) -> Vec<(String, usize)> {
        let templates: Vec<_> = templates
            .iter()
            .map(|(n, s)| ((*n).to_owned(), (*s).to_owned()))
            .collect();
        terms_mentions(&templates, "home.html")
            .into_iter()
            .map(|m| (m.template, m.line))
            .collect()
    }

    #[test]
    fn a_mention_in_any_branch_is_found_with_its_line() {
        let home = "<ol>\n{% for post in posts %}\n{% if theme_settings.show %}\
                    {{ post.terms | length }}{% endif %}{% endfor %}";
        assert_eq!(mentions(&[("home.html", home)]), [("home.html".into(), 3)]);
    }

    #[test]
    fn subscripts_and_attr_strings_count() {
        for code in [
            r#"{{ post["terms"] }}"#,
            "{{ post['terms'] }}",
            r#"{{ post | attr("terms") }}"#,
            "{%- set t = post.terms -%}",
        ] {
            assert_eq!(mentions(&[("home.html", code)]).len(), 1, "{code}");
        }
    }

    #[test]
    fn html_comments_other_words_and_other_strings_do_not_count() {
        let home = r#"<ul class="terms">terms</ul>{# post.terms #}{{ post.title }}{% set x = "our terms" %}{{ term_list }}{{ my_terms }}{{ 1terms }}"#;
        assert_eq!(mentions(&[("home.html", home)]), Vec::new());
    }

    #[test]
    fn literal_includes_and_imports_are_followed_but_extends_is_not() {
        let base = "{% block main %}{{ terms }}{% endblock %}";
        let partial = "\n\n{{ post.terms }}";
        let macros = "{% macro chips(p) %}{{ p.terms }}{% endmacro %}";
        let home = r#"{% extends "base.html" %}{% block main %}{% include "404.html" %}{% from "form.html" import chips %}{% endblock %}"#;
        let found = mentions(&[
            ("home.html", home),
            ("base.html", base),
            ("404.html", partial),
            ("form.html", macros),
        ]);
        let mut templates: Vec<_> = found.iter().map(|(t, _)| t.as_str()).collect();
        templates.sort();
        assert_eq!(templates, ["404.html", "form.html"]);
        assert!(found.contains(&("404.html".to_owned(), 3)));
    }

    #[test]
    fn include_lists_and_cycles_are_handled() {
        let home = r#"{% include ["404.html", "form.html"] ignore missing %}"#;
        let found = mentions(&[
            ("home.html", home),
            ("404.html", r#"{% include "home.html" %}"#),
            ("form.html", "{{ post.terms }}"),
        ]);
        assert_eq!(found, [("form.html".to_owned(), 1)]);
    }
}
