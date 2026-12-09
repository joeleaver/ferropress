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

/// Whether a body is block-editor markup.
pub fn has_blocks(content: &str) -> bool {
    content.contains("<!-- wp:")
}

/// A block delimiter found in the body.
struct Delimiter<'s> {
    start: usize,
    end: usize,
    closer: bool,
    void: bool,
    name: String,
    attrs: &'s str,
}

/// The next delimiter at or after `from`.
fn next_delimiter(s: &str, mut from: usize) -> Option<Delimiter<'_>> {
    while let Some(rel) = s[from..].find("<!--") {
        let start = from + rel;
        let body_start = start + 4;
        let end_rel = s[body_start..].find("-->")?;
        let end = body_start + end_rel + 3;
        if let Some(d) = delimiter_body(&s[body_start..body_start + end_rel], start, end) {
            return Some(d);
        }
        from = body_start;
    }
    None
}

/// Read ` /wp:name {attrs} /` (the text between `<!--` and `-->`).
fn delimiter_body(body: &str, start: usize, end: usize) -> Option<Delimiter<'_>> {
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
    let mut tail = rest[name_len..].trim();
    // The name's characters include `/` (for the namespace), so a void marker with
    // no space before it (`wp:spacer/-->`) ends up on the name.
    let mut void = rest[..name_len].ends_with('/');
    if let Some(t) = tail.strip_suffix('/') {
        void = true;
        tail = t.trim_end();
    }
    if !tail.is_empty() && !(tail.starts_with('{') && tail.ends_with('}')) {
        return None;
    }
    Some(Delimiter {
        start,
        end,
        closer,
        void,
        name,
        attrs: tail,
    })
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

    while let Some(d) = next_delimiter(s, pos) {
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
}
