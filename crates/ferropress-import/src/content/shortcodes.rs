//! Shortcodes: `[name attr="value"]…[/name]`.
//!
//! WordPress expands shortcodes when it shows a post, so an export holds them as
//! written. Before the HTML is parsed, each shortcode the importer understands is
//! replaced by an empty `<fp-shortcode data-i="N">` placeholder element, so the
//! HTML walker meets it where it stood; the walker hands it back here
//! ([`Converter::shortcode_element`]) to become blocks.
//!
//! - `[caption]` → an image with its caption; `[gallery]` → a gallery;
//!   `[embed]` → an embed; `[code]` / `[sourcecode]` → a code block.
//! - `[audio]`, `[video]` → a link to the file, `[playlist]` → removed: Ferropress
//!   media holds images only (Warning `non_image_media`).
//! - Any other clear shortcode — one with `name=value` attributes, a closing
//!   tag, or a self-closing slash — belonged to a plugin, whose output is not in
//!   the export: it is removed, an enclosing one keeping its content (Warning
//!   `shortcode_dropped`).
//! - A form plugin's shortcode (`[contact-form-7]`, Jetpack's `[contact-form]`…,
//!   [`crate::forms`]) is removed with whatever it encloses, however it is written,
//!   and reported once (Warning `form_found`); in a comment it is any other
//!   shortcode.
//! - A bare `[word]` may be a plugin's shortcode or just text in brackets: it is
//!   kept as text (Note `shortcode_kept_as_text`).
//! - `[[name]]` is WordPress's escape for showing a shortcode as text: it becomes
//!   `[name]`.
//! - Shortcodes inside markup (a tag's attribute values, a comment, CDATA,
//!   `<pre>` / `<code>`) are left as written ([`super::markup`]).

use std::collections::HashMap;

use ferropress_core::{Block, BlockKind, InlineRun, media_url};
use scraper::ElementRef;

use super::figures::{ImageHint, find_image, text_around_image};
use super::font_size::worn::Text;
use super::html::{Flow, Mode};
use super::markup::Markup;
use super::parse::plain_text;
use super::{Converter, block, embeds, gutenberg};
use crate::report::{Issue, Level};

/// The placeholder element's name.
pub(crate) const SHORTCODE_TAG: &str = "fp-shortcode";

/// The attribute of a placeholder whose shortcode has words of its own.
pub(crate) const HAS_WORDS: &str = "data-words";

/// The name of the placeholder that stands for a self-closing block's marker
/// ([`Converter::block_in_text`]), one no shortcode can have.
const BLOCK_MARKER: &str = "<!-- wp:";

/// Shortcodes the importer turns into blocks.
const KNOWN: [&str; 9] = [
    "caption",
    "wp_caption",
    "gallery",
    "embed",
    "audio",
    "video",
    "playlist",
    "code",
    "sourcecode",
];

/// A shortcode taken out of the HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shortcode {
    pub(crate) name: String,
    /// `key=value` attributes, keys lowercased, in order.
    pub(crate) attrs: Vec<(String, String)>,
    /// Values with no key (`[embed https://…]`).
    pub(crate) positional: Vec<String>,
    /// What an enclosing shortcode wraps.
    pub(crate) content: Option<String>,
    /// The shortcode as written.
    pub(crate) raw: String,
}

impl Shortcode {
    pub(crate) fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    }

    /// Whether it shows words written in it, and not only what it names.
    fn has_words(&self) -> bool {
        let content = || self.content.as_deref().unwrap_or_default();
        match self.name.as_str() {
            "code" | "sourcecode" => !content().trim().is_empty(),
            "caption" | "wp_caption" => {
                self.attr("caption").is_some() || !plain_text(content()).is_empty()
            }
            _ => false,
        }
    }
}

/// An opening tag found at some `[`.
pub(crate) struct Tag<'s> {
    pub(crate) name: &'s str,
    pub(crate) attr_text: &'s str,
    pub(crate) self_closing: bool,
    /// Just after the opener's `]`.
    pub(crate) after_open: usize,
}

/// Parse the opening tag at `start` (the `[`).
pub(crate) fn open_tag(s: &str, start: usize) -> Option<Tag<'_>> {
    let rest = &s[start + 1..];
    let name_len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    let name = &rest[..name_len];
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let after_name = &rest[name_len..];
    if !after_name.starts_with([' ', '\t', '\n', '\r', ']', '/']) {
        return None;
    }
    // The opener ends at the first `]`; a `[` before it means this is not one.
    let close = after_name.find(['[', ']'])?;
    if !after_name[close..].starts_with(']') {
        return None;
    }
    let attr_text = &after_name[..close];
    let trimmed = attr_text.trim_end();
    let self_closing = trimmed.ends_with('/');
    let attr_text = if self_closing {
        &trimmed[..trimmed.len() - 1]
    } else {
        attr_text
    };
    Some(Tag {
        name,
        attr_text,
        self_closing,
        after_open: start + 1 + name_len + close + 1,
    })
}

/// `shortcode_parse_atts`: `a="x" b='y' c=z "pos" pos`.
pub(crate) fn parse_attrs(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    // WordPress reads non-breaking spaces and zero-width spaces as spaces here.
    let text = text.replace(['\u{a0}', '\u{200b}'], " ");
    let mut attrs = Vec::new();
    let mut positional = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let key_len = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == ':'))
            .unwrap_or(rest.len());
        let after_key = rest[key_len..].trim_start();
        if key_len > 0 && after_key.starts_with('=') {
            let key = rest[..key_len].to_ascii_lowercase();
            let (value, tail) = value(after_key[1..].trim_start());
            attrs.push((key, value));
            rest = tail.trim_start();
        } else {
            let (value, tail) = value(rest);
            positional.push(value);
            rest = tail.trim_start();
        }
    }
    (attrs, positional)
}

/// A quoted or bare value, and what follows it.
fn value(s: &str) -> (String, &str) {
    for quote in ['"', '\'', '\u{201c}', '\u{201d}', '\u{2033}'] {
        if let Some(inner) = s.strip_prefix(quote) {
            let close = [quote, '\u{201d}', '\u{2033}'];
            return match inner.find(close) {
                Some(end) => {
                    let after = &inner[end..];
                    let skip = after.chars().next().map_or(0, char::len_utf8);
                    (inner[..end].to_owned(), &after[skip..])
                }
                None => (inner.to_owned(), ""),
            };
        }
    }
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    (s[..end].to_owned(), &s[end..])
}

/// Where each shortcode name's next closing tag is, so that many openers of one
/// name search the text once, not once each.
#[derive(Default)]
pub(crate) struct Closers(HashMap<String, Option<usize>>);

impl Closers {
    /// The first `[/name]` at or after `from` (positions only grow within one
    /// expansion, so a cached answer before `from` is searched again from there,
    /// and "none" stays none).
    fn find(&mut self, s: &str, name: &str, from: usize) -> Option<usize> {
        if let Some(cached) = self.0.get(name)
            && cached.is_none_or(|at| at >= from)
        {
            return *cached;
        }
        let closer = format!("[/{name}]");
        let found = s[from..].find(&closer).map(|rel| from + rel);
        self.0.insert(name.to_owned(), found);
        found
    }
}

/// The opening tag at `start` and where the whole shortcode ends: after its
/// closing tag when it has one, else after the opener. `None`: not a shortcode.
pub(crate) fn whole_shortcode<'s>(
    s: &'s str,
    start: usize,
    closers: &mut Closers,
) -> Option<(Tag<'s>, usize)> {
    let tag = open_tag(s, start)?;
    if tag.self_closing {
        let end = tag.after_open;
        return Some((tag, end));
    }
    let end = closers
        .find(s, tag.name, tag.after_open)
        .map_or(tag.after_open, |at| at + tag.name.len() + 3);
    Some((tag, end))
}

/// Put the placeholder of `code` into the HTML.
fn placeholder(code: Shortcode, out: &mut String, codes: &mut Vec<Shortcode>) {
    let index = codes.len();
    let words = if code.has_words() { HAS_WORDS } else { "" };
    codes.push(code);
    out.push_str(&format!(
        "<{SHORTCODE_TAG} data-i=\"{index}\" {words}></{SHORTCODE_TAG}>"
    ));
}

impl Converter<'_, '_> {
    /// Replace the shortcodes in `content` with placeholders (or with their
    /// content, or nothing); returns the HTML and the shortcodes by placeholder
    /// index.
    pub(crate) fn expand_shortcodes(&mut self, content: &str) -> (String, Vec<Shortcode>) {
        let mut codes = Vec::new();
        let html = self.expand_into(content, &mut codes);
        (html, codes)
    }

    fn expand_into(&mut self, s: &str, codes: &mut Vec<Shortcode>) -> String {
        if !self.enter() {
            // Shortcodes nested past the limit stay as written (reported once).
            return s.to_owned();
        }
        let mut out = String::with_capacity(s.len());
        let mut closers = Closers::default();
        let mut markup = Markup::default();
        let mut i = 0;
        while let Some(rel) = s[i..].find(['[', '<']) {
            let start = i + rel;
            out.push_str(&s[i..start]);
            i = if self.divi.blocks_in_text
                && s[start..].starts_with("<!--")
                && let Some(end) = gutenberg::void_block(s, start)
            {
                let code = Shortcode {
                    name: BLOCK_MARKER.to_owned(),
                    attrs: Vec::new(),
                    positional: Vec::new(),
                    content: None,
                    raw: s[start..end].to_owned(),
                };
                placeholder(code, &mut out, codes);
                end
            } else if s[start..].starts_with('<') {
                // Markup is copied as written (see [`super::markup`] for what
                // that covers).
                let end = markup.skip(s, start);
                out.push_str(&s[start..end]);
                end
            } else {
                self.one_shortcode(s, start, &mut out, codes, &mut closers)
            };
        }
        out.push_str(&s[i..]);
        self.leave();
        out
    }

    /// Handle what starts at the `[` at `start`; returns where to go on from.
    fn one_shortcode(
        &mut self,
        s: &str,
        start: usize,
        out: &mut String,
        codes: &mut Vec<Shortcode>,
        closers: &mut Closers,
    ) -> usize {
        // `[[name …]]`: shown as text, without the outer brackets.
        if s[start + 1..].starts_with('[')
            && let Some((_, end)) = whole_shortcode(s, start + 1, closers)
            && s[end..].starts_with(']')
        {
            out.push_str(&s[start + 1..end]);
            return end + 1;
        }
        let Some((tag, end)) = whole_shortcode(s, start, closers) else {
            out.push('[');
            return start + 1;
        };
        let raw = &s[start..end];
        let content = (!tag.self_closing && end > tag.after_open)
            .then(|| {
                let closer = format!("[/{}]", tag.name);
                s[tag.after_open..end - closer.len()].to_owned()
            })
            .filter(|_| raw.ends_with(&format!("[/{}]", tag.name)));
        let name = tag.name.to_ascii_lowercase();
        if let Some(plugin) = crate::forms::shortcode_plugin(&name)
            && self.form_shortcodes
        {
            // A form (an enclosing one's content is its fields): one finding, and
            // nothing left behind, however it is written (a bare `[contact-form]`
            // shows Jetpack's default form).
            let (attrs, positional) = parse_attrs(tag.attr_text);
            let code = Shortcode {
                name,
                attrs,
                positional,
                content,
                raw: raw.to_owned(),
            };
            self.form_shortcode(&code, plugin);
            return end;
        }
        if KNOWN.contains(&name.as_str()) {
            let (attrs, positional) = parse_attrs(tag.attr_text);
            let code = Shortcode {
                name,
                attrs,
                positional,
                content,
                raw: raw.to_owned(),
            };
            placeholder(code, out, codes);
            return end;
        }
        let clear = tag.self_closing || content.is_some() || tag.attr_text.contains('=');
        if !clear {
            self.issue(
                Issue::new(
                    Level::Note,
                    "shortcode_kept_as_text",
                    "a bracketed word that may be a plugin's shortcode was kept as text",
                )
                .with_detail(raw),
            );
            out.push_str(raw);
            return end;
        }
        let opener = &s[start..tag.after_open];
        let what = if content.is_some() {
            "its content was kept"
        } else {
            "it had no content"
        };
        self.issue(
            Issue::new(
                Level::Warning,
                "shortcode_dropped",
                format!(
                    "removed the [{}] shortcode: its plugin's output is not in the export ({what})",
                    tag.name
                ),
            )
            .with_detail(opener),
        );
        if let Some(content) = content {
            let inner = self.expand_into(&content, codes);
            out.push_str(&inner);
        }
        end
    }

    /// A placeholder met by the HTML walker.
    pub(crate) fn shortcode_element(&mut self, el: ElementRef, f: &mut Flow) {
        self.under_shortcode(el, f, |conv, f| conv.placeholder(el, f));
    }

    fn placeholder(&mut self, el: ElementRef, f: &mut Flow) {
        let Some(code) = el
            .value()
            .attr("data-i")
            .and_then(|i| i.parse::<usize>().ok())
            .and_then(|i| f.codes.get(i))
            .cloned()
        else {
            return;
        };
        match code.name.as_str() {
            BLOCK_MARKER => self.block_in_text(&code.raw, &mut f.out),
            "caption" | "wp_caption" => self.caption_shortcode(&code, f),
            "gallery" => self.gallery_shortcode(&code, f),
            "embed" => {
                let url = code
                    .content
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .or_else(|| code.attr("src"))
                    .or_else(|| code.positional.first().map(String::as_str))
                    .unwrap_or_default()
                    .to_owned();
                let provider = embeds::provider_from_url(&url);
                self.embed(&provider, &url, f);
            }
            "audio" | "video" => {
                let src = code
                    .attr("src")
                    .or_else(|| {
                        [
                            "mp3", "m4a", "ogg", "oga", "wav", "wma", "flac", "mp4", "m4v", "webm",
                            "ogv", "wmv", "flv", "mov",
                        ]
                        .iter()
                        .find_map(|k| code.attr(k))
                    })
                    .or_else(|| code.content.as_deref().map(str::trim))
                    .unwrap_or_default()
                    .to_owned();
                self.media_link(&code.name, &src, f);
            }
            "playlist" => self.issue(
                Issue::new(
                    Level::Warning,
                    "non_image_media",
                    "removed a [playlist]: Ferropress media holds images only",
                )
                .with_detail(&code.raw),
            ),
            "code" | "sourcecode" => {
                let language = code
                    .attr("language")
                    .or_else(|| code.attr("lang"))
                    .map(str::to_owned);
                let source = code.content.unwrap_or_default();
                let source = source.trim_matches(['\n', '\r']).trim_end().to_owned();
                if !source.is_empty() {
                    self.shown_bare();
                    f.out.push(block(BlockKind::Code { language, source }));
                }
            }
            _ => {}
        }
    }

    /// `[caption id="attachment_12" align="alignleft" width="300"]<a><img></a> Text[/caption]`.
    fn caption_shortcode(&mut self, code: &Shortcode, f: &mut Flow) {
        let content = code.content.clone().unwrap_or_default();
        // The content may hold further shortcodes and HTML; it is read as HTML.
        let (inner, inner_codes) = self.expand_shortcodes(&content);
        let mut nested = Flow::new(Mode::Html, &inner_codes);
        nested.size = f.size.clone();
        nested.top = false;
        let blocks = self
            .read_html(&inner, |conv, doc| {
                conv.captioned(code, doc.root_element(), nested)
            })
            .unwrap_or_else(|text| text);
        f.out.extend(blocks);
    }

    /// What a `[caption]` holds (`root`), its text collected by `f`.
    fn captioned(&mut self, code: &Shortcode, root: ElementRef, mut f: Flow) -> Vec<Block> {
        let Some((img, a)) = find_image(root) else {
            // No image: whatever is there, as blocks.
            f.mode = Mode::Autop;
            self.block_children(*root, &mut f);
            self.flush(&mut f);
            return f.out;
        };
        let caption = match code.attr("caption") {
            Some(text) => {
                let run = InlineRun {
                    text: self.text_of(text),
                    marks: Vec::new(),
                    href: None,
                    new_window: false,
                    color: None,
                };
                Text::unplaced(vec![run], f.size.clone())
            }
            None => text_around_image(self, root, &f),
        };
        let caption = caption.without_blank_runs();
        let link = a.and_then(|a| self.image_link(a));
        let hint = ImageHint {
            id: code
                .attr("id")
                .and_then(|id| id.strip_prefix("attachment_"))
                .and_then(|n| n.parse().ok()),
            align: code
                .attr("align")
                .and_then(|a| a.strip_prefix("align"))
                .filter(|a| *a != "none")
                .map(str::to_owned),
            width: code.attr("width").and_then(|w| w.parse().ok()),
            caption,
            link,
            enlarge: false,
        };
        self.image(img, hint).into_blocks()
    }

    /// `[gallery ids="1,2,3" columns="3" link="file"]`, or with no ids the images
    /// attached to the post.
    fn gallery_shortcode(&mut self, code: &Shortcode, f: &mut Flow) {
        let list = |key: &str| -> Vec<u64> {
            code.attr(key)
                .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
                .unwrap_or_default()
        };
        let mut ids = list("ids");
        if ids.is_empty() {
            ids = list("include");
        }
        if ids.is_empty() {
            let parent = code
                .attr("id")
                .and_then(|p| p.parse().ok())
                .unwrap_or(self.ctx.item);
            let mut attached: Vec<_> = self
                .ctx
                .attachments
                .iter()
                .filter(|(_, a)| a.parent == parent && a.is_image)
                .map(|(id, a)| (a.menu_order, *id))
                .collect();
            attached.sort_unstable();
            let exclude = list("exclude");
            ids = attached
                .into_iter()
                .map(|(_, id)| id)
                .filter(|id| !exclude.contains(id))
                .collect();
        }
        if code.attr("orderby").is_some_and(|o| {
            !o.eq_ignore_ascii_case("post__in") && !o.eq_ignore_ascii_case("menu_order")
        }) {
            self.issue(
                Issue::new(
                    Level::Note,
                    "gallery_order_fixed",
                    "a gallery's order setting (such as random) is not carried over; its images keep the listed order",
                )
                .with_detail(&code.raw),
            );
        }
        let link_mode = code
            .attr("link")
            .unwrap_or("attachment")
            .to_ascii_lowercase();
        let mut images = Vec::new();
        for id in &ids {
            let Some(info) = self.ctx.attachments.get(id).cloned() else {
                self.issue(
                    Issue::new(
                        Level::Warning,
                        "media_unresolved",
                        format!("a gallery names attachment {id}, which is not in the export"),
                    )
                    .with_detail(&code.raw),
                );
                continue;
            };
            let Some(token) = self.ctx.resolve.media(*id) else {
                self.issue(
                    Issue::new(
                        Level::Warning,
                        "media_unresolved",
                        format!("a gallery image (attachment {id}) was not imported"),
                    )
                    .with_detail(&code.raw),
                );
                continue;
            };
            let href = (link_mode != "none").then(|| media_url(&token));
            let caption = if info.caption.trim().is_empty() {
                Vec::new()
            } else {
                self.shown_bare();
                vec![InlineRun {
                    text: self.text_of(&info.caption),
                    marks: Vec::new(),
                    href: None,
                    new_window: false,
                    color: None,
                }]
            };
            images.push(block(BlockKind::Image {
                media: token,
                alt: info.alt.trim().to_owned(),
                caption,
                align: None,
                href,
                width: None,
                enlarge: false,
            }));
        }
        // WordPress: 3 columns by default; 0 means one row of them all.
        let columns = match code.attr("columns").and_then(|c| c.parse::<usize>().ok()) {
            Some(0) => images.len(),
            Some(n) => n,
            None => 3,
        };
        let columns = u8::try_from(columns.clamp(1, 8)).unwrap_or(8);
        if images.is_empty() {
            self.issue(
                Issue::new(
                    Level::Warning,
                    "element_dropped",
                    "a gallery with no imported images was removed",
                )
                .with_detail(&code.raw),
            );
        }
        self.push_gallery(images, Some(columns), None, f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_parse_like_wordpress() {
        let (attrs, pos) = parse_attrs(
            r#"id="attachment_5" align='alignleft' width=300 https://x.test/a "two words""#,
        );
        assert_eq!(
            attrs,
            vec![
                ("id".to_owned(), "attachment_5".to_owned()),
                ("align".to_owned(), "alignleft".to_owned()),
                ("width".to_owned(), "300".to_owned()),
            ]
        );
        assert_eq!(
            pos,
            vec!["https://x.test/a".to_owned(), "two words".to_owned()]
        );
        // Curly quotes from a classic editor's smart quotes.
        let (attrs, _) = parse_attrs("ids=\u{201d}1,2\u{201d}");
        assert_eq!(attrs, vec![("ids".to_owned(), "1,2".to_owned())]);
    }

    #[test]
    fn open_tags() {
        let s = "[gallery ids=\"1\" /] [caption]x[/caption] [1] [a[b]";
        let t = open_tag(s, 0).unwrap();
        assert_eq!((t.name, t.self_closing), ("gallery", true));
        let at = s.find("[caption").unwrap();
        assert_eq!(open_tag(s, at).unwrap().name, "caption");
        assert!(open_tag(s, s.find("[1]").unwrap()).is_none());
        assert!(open_tag(s, s.find("[a[").unwrap()).is_none());
    }
}
