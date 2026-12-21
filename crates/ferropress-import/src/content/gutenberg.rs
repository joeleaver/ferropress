//! The block editor's serialization: HTML with each block wrapped in comments,
//!
//! ```text
//! <!-- wp:image {"id":12,"align":"left"} -->
//! <figure class="wp-block-image alignleft"><img src="…" class="wp-image-12"/></figure>
//! <!-- /wp:image -->
//! ```
//!
//! — or a single self-closing comment for a block with no HTML
//! (`<!-- wp:latest-posts {"postsToShow":3} /-->`). Blocks nest; a name without a
//! namespace is `core/`. HTML between top-level blocks is classic content, which
//! WordPress treats as a `core/freeform` block, and so does this parser.
//!
//! This follows WordPress's own parser (`WP_Block_Parser`): the attributes are a
//! JSON object, and the editor escapes `--` inside it, so a delimiter ends at the
//! first `-->`. A closer with no opener is ignored; blocks still open at the end
//! of the body are closed there.

use serde_json::Value;

/// A parsed block.
#[derive(Debug, Clone, PartialEq)]
pub struct GBlock {
    /// The full name, namespace included (`core/paragraph`).
    pub name: String,
    /// The attributes object (`Value::Null` when there are none).
    pub attrs: Value,
    /// The block's HTML and inner blocks, in order.
    pub inner: Vec<Inner>,
    /// The block's opening delimiter as written (for the report; empty for
    /// `core/freeform`, which has none).
    pub opener: String,
}

/// A piece of a block's content.
#[derive(Debug, Clone, PartialEq)]
pub enum Inner {
    Html(String),
    Block(GBlock),
}

impl GBlock {
    /// The block's saved HTML with its inner blocks' HTML in place and every
    /// delimiter removed: what WordPress shows for a block with no render callback.
    pub fn html(&self) -> String {
        let mut out = String::new();
        self.push_html(&mut out);
        out
    }

    fn push_html(&self, out: &mut String) {
        for piece in &self.inner {
            match piece {
                Inner::Html(h) => out.push_str(h),
                Inner::Block(b) => b.push_html(out),
            }
        }
    }

    /// [`Self::html`] to convert the block from: each block's own *Link* colour, which
    /// WordPress draws with a rule it writes when it shows the page and the saved HTML
    /// doesn't have, stands on that block's element as [`LINK_COLOR_ATTR`].
    pub(crate) fn html_with_link_colors(&self) -> String {
        let mut out = String::new();
        self.push_html_with_link_colors(&mut out);
        out
    }

    fn push_html_with_link_colors(&self, out: &mut String) {
        let mut color = self.link_color();
        for piece in &self.inner {
            match piece {
                Inner::Html(h) => match color.as_ref().zip(first_tag_name_end(h)) {
                    Some((value, at)) => {
                        out.push_str(&h[..at]);
                        out.push_str(&format!(" {LINK_COLOR_ATTR}=\"{value}\""));
                        out.push_str(&h[at..]);
                        color = None;
                    }
                    None => out.push_str(h),
                },
                Inner::Block(b) => b.push_html_with_link_colors(out),
            }
        }
    }

    /// The colour the block sets for the links in it (`style.elements.link.color.text`, the
    /// editor's *Link* colour), as CSS. The editor sets it along with the text colour while
    /// the two are the same.
    pub(crate) fn link_color(&self) -> Option<String> {
        let value = ["style", "elements", "link", "color", "text"]
            .iter()
            .try_fold(&self.attrs, |v, k| v.get(k))?
            .as_str()?
            .trim();
        // It goes into an attribute, so a character no colour has becomes one that is safe
        // there, and the value stays no colour (and is reported).
        let value: String = preset_as_css(value)
            .chars()
            .map(|c| match c {
                c if c.is_alphanumeric() => c,
                '#' | '(' | ')' | ',' | '.' | '%' | '/' | '-' | '_' | ' ' => c,
                _ => '?',
            })
            .collect();
        (!value.is_empty()).then_some(value)
    }

    /// The inner blocks.
    pub fn blocks(&self) -> impl Iterator<Item = &GBlock> {
        self.inner.iter().filter_map(|i| match i {
            Inner::Block(b) => Some(b),
            Inner::Html(_) => None,
        })
    }

    /// A string attribute.
    pub fn attr_str(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).and_then(Value::as_str)
    }

    /// Whether the block turns WordPress's "enlarge on click" on for itself
    /// (`"lightbox":{"enabled":true}`, WordPress 6.4+). Left out, WordPress uses the theme's
    /// or the site's global setting, which an export doesn't carry.
    pub fn lightbox_enabled(&self) -> bool {
        self.attrs
            .get("lightbox")
            .and_then(|l| l.get("enabled"))
            .and_then(Value::as_bool)
            == Some(true)
    }

    /// A numeric attribute, also from a numeric string.
    pub fn attr_u64(&self, key: &str) -> Option<u64> {
        match self.attrs.get(key)? {
            Value::Number(n) => n
                .as_u64()
                .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64)),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    /// The block's opening delimiter (for a report line that should not carry the
    /// whole block).
    pub fn opener(&self) -> &str {
        &self.opener
    }
}

/// The attribute [`GBlock::html_with_link_colors`] adds.
pub(crate) const LINK_COLOR_ATTR: &str = "data-fp-link-color";

/// A block attribute's colour as CSS: `var:preset|color|accent` is how WordPress writes
/// `var(--wp--preset--color--accent)` there.
pub(crate) fn preset_as_css(value: &str) -> String {
    match value.strip_prefix("var:preset|color|") {
        Some(slug) => format!("var(--wp--preset--color--{slug})"),
        None => value.to_owned(),
    }
}

/// Where the name of the first start tag in `html` ends.
fn first_tag_name_end(html: &str) -> Option<usize> {
    let name = html
        .match_indices('<')
        .map(|(i, _)| i + 1)
        .find(|i| html[*i..].starts_with(|c: char| c.is_ascii_alphabetic()))?;
    let len = html[name..].find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))?;
    Some(name + len)
}

/// Whether a body is block-editor markup.
pub fn has_blocks(content: &str) -> bool {
    content.contains("<!-- wp:")
}

/// A block delimiter found in the body.
pub(super) struct Delimiter<'s> {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) closer: bool,
    /// Self-closing (`<!-- wp:latest-posts /-->`): a whole block.
    pub(super) void: bool,
    pub(super) name: String,
    attrs: &'s str,
}

/// Where a comment ends, and what its text ends with.
#[derive(Clone, Copy)]
struct CommentEnd {
    /// Where its `-->` starts.
    at: usize,
    /// Where its text ends, without the `/` of a self-closing delimiter and the spaces
    /// around it.
    text: usize,
    /// Where that `/` is.
    slash: Option<usize>,
}

impl CommentEnd {
    fn find(s: &str, from: usize) -> Option<Self> {
        let at = from + s[from..].find("-->")?;
        let text = s[..at].trim_end();
        Some(match text.strip_suffix('/') {
            Some(before) => CommentEnd {
                at,
                text: before.trim_end().len(),
                slash: Some(before.len()),
            },
            None => CommentEnd {
                at,
                text: text.len(),
                slash: None,
            },
        })
    }
}

/// Every delimiter in `s`, in order.
pub(super) fn delimiters(s: &str) -> Delimiters<'_> {
    Delimiters {
        s,
        pos: 0,
        ends: None,
    }
}

/// The iterator [`delimiters`] gives. It reads the text once: the end of a comment is
/// looked for once however many `<!--` come before it.
pub(super) struct Delimiters<'s> {
    s: &'s str,
    pos: usize,
    ends: Option<CommentEnd>,
}

impl<'s> Iterator for Delimiters<'s> {
    type Item = Delimiter<'s>;

    fn next(&mut self) -> Option<Delimiter<'s>> {
        while let Some(rel) = self.s[self.pos..].find("<!--") {
            let start = self.pos + rel;
            let body = start + 4;
            let ends = match self.ends.filter(|e| e.at >= body) {
                Some(ends) => ends,
                None => CommentEnd::find(self.s, body)?,
            };
            self.ends = Some(ends);
            if let Some(d) = delimiter_at(self.s, start, ends) {
                self.pos = d.end;
                return Some(d);
            }
            self.pos = body;
        }
        None
    }
}

/// Read ` /wp:name {attrs} /`, the text of the comment that starts at `start`.
fn delimiter_at(s: &str, start: usize, ends: CommentEnd) -> Option<Delimiter<'_>> {
    let body = &s[start + 4..ends.at];
    // At least one space must follow `<!--`.
    if !body.starts_with(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    let mut rest = body.trim_start();
    let closer = rest.starts_with('/');
    if closer {
        rest = &rest[1..];
    }
    rest = rest.strip_prefix("wp:")?;
    let name_len = rest
        .find(|c: char| {
            !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '/'))
        })
        .unwrap_or(rest.len());
    let raw_name = rest[..name_len].trim_end_matches('/');
    if raw_name.is_empty() || !raw_name.starts_with(|c: char| c.is_ascii_lowercase()) {
        return None;
    }
    let name = if raw_name.contains('/') {
        raw_name.to_owned()
    } else {
        format!("core/{raw_name}")
    };
    let name_end = ends.at - rest.len() + name_len;
    // The name's characters include `/` (for the namespace), so a void marker with
    // no space before it (`wp:spacer/-->`) ends up on the name.
    let void = rest[..name_len].ends_with('/') || ends.slash.is_some_and(|at| at >= name_end);
    let attrs = s.get(name_end..ends.text).unwrap_or_default().trim_start();
    if !attrs.is_empty() && !(attrs.starts_with('{') && attrs.ends_with('}')) {
        return None;
    }
    Some(Delimiter {
        start,
        end: ends.at + 3,
        closer,
        void,
        name,
        attrs,
    })
}

/// Just after the self-closing block (`<!-- wp:latest-posts /-->`) that starts at
/// `start`, if one does.
pub(super) fn void_block(s: &str, start: usize) -> Option<usize> {
    let d = delimiter_at(s, start, CommentEnd::find(s, start + 4)?)?;
    (d.void && !d.closer).then_some(d.end)
}

/// A block being read: its opener and what it holds so far.
struct Open {
    name: String,
    attrs: Value,
    inner: Vec<Inner>,
    opener: String,
}

/// How deep blocks may nest. Deeper openers (and their closers) are read as
/// plain HTML comments, so their content is kept, one level up; real content
/// never nests this deep, and hostile input cannot drive the converter's
/// recursion past it.
pub(crate) const MAX_BLOCK_DEPTH: usize = 64;

/// Parse a body into its top-level blocks. HTML between them becomes
/// `core/freeform` blocks (whitespace-only stretches are dropped).
pub fn parse(s: &str) -> Vec<GBlock> {
    let mut top: Vec<GBlock> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut pos = 0;

    let push_html = |stack: &mut Vec<Open>, top: &mut Vec<GBlock>, html: &str| {
        if html.is_empty() {
            return;
        }
        match stack.last_mut() {
            Some(open) => open.inner.push(Inner::Html(html.to_owned())),
            None if !html.trim().is_empty() => top.push(GBlock {
                name: "core/freeform".to_owned(),
                attrs: Value::Null,
                inner: vec![Inner::Html(html.to_owned())],
                opener: String::new(),
            }),
            None => {}
        }
    };
    let attach =
        |stack: &mut Vec<Open>, top: &mut Vec<GBlock>, block: GBlock| match stack.last_mut() {
            Some(open) => open.inner.push(Inner::Block(block)),
            None => top.push(block),
        };

    for d in delimiters(s) {
        push_html(&mut stack, &mut top, &s[pos..d.start]);
        pos = d.end;
        let attrs = if d.attrs.is_empty() {
            Value::Null
        } else {
            // Attributes that are not valid JSON are WordPress's `null` too.
            serde_json::from_str(d.attrs).unwrap_or(Value::Null)
        };
        if d.closer {
            let Some(depth) = stack.iter().rposition(|o| o.name == d.name) else {
                if stack.len() >= MAX_BLOCK_DEPTH {
                    push_html(&mut stack, &mut top, &s[d.start..d.end]);
                }
                continue; // a closer with no opener
            };
            while stack.len() > depth {
                let open = stack.pop().expect("depth < len");
                let block = GBlock {
                    name: open.name,
                    attrs: open.attrs,
                    inner: open.inner,
                    opener: open.opener,
                };
                attach(&mut stack, &mut top, block);
            }
        } else if d.void {
            let block = GBlock {
                name: d.name,
                attrs,
                inner: Vec::new(),
                opener: s[d.start..d.end].to_owned(),
            };
            attach(&mut stack, &mut top, block);
        } else if stack.len() >= MAX_BLOCK_DEPTH {
            push_html(&mut stack, &mut top, &s[d.start..d.end]);
        } else {
            stack.push(Open {
                name: d.name,
                attrs,
                inner: Vec::new(),
                opener: s[d.start..d.end].to_owned(),
            });
        }
    }
    push_html(&mut stack, &mut top, &s[pos..]);
    while let Some(open) = stack.pop() {
        let block = GBlock {
            name: open.name,
            attrs: open.attrs,
            inner: open.inner,
            opener: open.opener,
        };
        attach(&mut stack, &mut top, block);
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_void_and_freeform() {
        let doc = r#"<p>classic</p>
<!-- wp:group {"layout":{"type":"flex"}} -->
<div class="wp-block-group"><!-- wp:paragraph -->
<p>Hi</p>
<!-- /wp:paragraph --></div>
<!-- /wp:group -->

<!-- wp:latest-posts {"postsToShow":3} /-->
<!-- wp:my-plugin/thing /-->"#;
        let blocks = parse(doc);
        let names: Vec<_> = blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "core/freeform",
                "core/group",
                "core/latest-posts",
                "my-plugin/thing"
            ]
        );
        let group = &blocks[1];
        assert_eq!(group.attrs["layout"]["type"], "flex");
        let inner: Vec<_> = group.blocks().map(|b| b.name.as_str()).collect();
        assert_eq!(inner, ["core/paragraph"]);
        assert_eq!(
            group.html(),
            "\n<div class=\"wp-block-group\">\n<p>Hi</p>\n</div>\n"
        );
        assert_eq!(blocks[2].attr_u64("postsToShow"), Some(3));
        assert!(blocks[2].inner.is_empty());
        assert_eq!(blocks[3].opener(), "<!-- wp:my-plugin/thing /-->");
    }

    #[test]
    fn ordinary_comments_and_stray_closers_are_html() {
        let doc =
            "<!-- wp:paragraph --><p>a<!-- note --></p><!-- /wp:paragraph --><!-- /wp:quote -->";
        let blocks = parse(doc);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].html(), "<p>a<!-- note --></p>");
    }

    #[test]
    fn unclosed_blocks_close_at_the_end() {
        let blocks = parse("<!-- wp:quote --><blockquote><!-- wp:paragraph --><p>x</p>");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].name, "core/quote");
        assert_eq!(blocks[0].blocks().next().unwrap().name, "core/paragraph");
        assert_eq!(blocks[0].html(), "<blockquote><p>x</p>");
    }

    #[test]
    fn bad_attribute_json_is_null() {
        let blocks = parse("<!-- wp:image {not json} /-->");
        assert_eq!(blocks[0].attrs, Value::Null);
        assert!(!has_blocks("<p>plain</p>"));
    }

    #[test]
    fn a_void_marker_is_read_with_and_without_spaces() {
        for s in [
            "<!-- wp:spacer/-->",
            "<!-- wp:spacer /-->",
            "<!-- wp:spacer / -->",
            "<!-- wp:spacer {\"height\":\"9px\"}/-->",
            "<!-- wp:spacer {\"height\":\"9px\"} /  -->",
        ] {
            let found: Vec<_> = delimiters(s).collect();
            assert_eq!(found.len(), 1, "{s}");
            assert!(found[0].void, "{s}");
            assert_eq!(found[0].name, "core/spacer", "{s}");
            assert_eq!(void_block(s, 0), Some(s.len()), "{s}");
        }
        assert_eq!(void_block("<!-- wp:spacer -->", 0), None);
        assert_eq!(void_block("<!-- wp:spacer {x} y /-->", 0), None);
        assert_eq!(void_block("<!-- note /-->", 0), None);
    }

    #[test]
    fn delimiters_are_found_in_linear_time() {
        let n = 200_000;
        for s in [
            format!("{}-->", "<!--".repeat(n)),
            format!("{}-->", "<!-- ".repeat(n)),
            format!("{}{}/-->", "<!-- wp:a {".repeat(n), " ".repeat(n)),
            format!("{}{}-->", "<!-- wp:a x".repeat(n), " ".repeat(n)),
        ] {
            let started = std::time::Instant::now();
            assert!(delimiters(&s).count() <= 1);
            let took = started.elapsed();
            assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        }
    }
}
