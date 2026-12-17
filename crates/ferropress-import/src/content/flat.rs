//! Markup too deep or tangled to parse into a tree ([`super::bound`]), kept as
//! plain paragraphs: straight from html5ever's tokenizer, in source order, no
//! tree built, linear in the length of the markup.
//!
//! All text is kept, the text of `<script>`, `<style>`, `<textarea>` and the
//! like included (as text); character references are decoded as the tokenizer
//! decodes them. Block-level tags and blank lines end a paragraph, a `<br>` is a
//! line break, and everything else (marks, links, lists, tables) is dropped.
//!
//! The tokenizer still needs to be told which start tags begin raw text and
//! whether `<![CDATA[` starts a CDATA section, which depends on whether the tree
//! builder reads the tag as HTML or as SVG or MathML, and that only the tree
//! builder (whose cost is what this avoids) can say for certain. So every
//! raw-text tag starts raw text and every `<![CDATA[` a section, which keeps
//! their content as text however the parser would have read them: where it
//! would have read markup there (a `<title>` in SVG, CDATA outside SVG and
//! MathML), that markup shows as text, and no text is lost to a wrong guess
//! (such as `<!--` in a `<script>` read as SVG, which would hide all that
//! follows in a comment).

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use ferropress_core::{Block, BlockKind};

use super::bound::names::raw_state;
use super::inline::{Runs, Style};

/// Tags that start or end a paragraph of their own.
const BLOCKS: [&str; 58] = [
    "address",
    "article",
    "aside",
    "audio",
    "blockquote",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "iframe",
    "img",
    "legend",
    "li",
    "listing",
    "main",
    "math",
    "menu",
    "nav",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "ol",
    "option",
    "p",
    "plaintext",
    "pre",
    "script",
    "section",
    "select",
    "style",
    "summary",
    "svg",
    "table",
    "td",
    "textarea",
    "th",
    "tr",
];

/// What the tokens amount to, in order.
enum Piece {
    Text(StrTendril),
    LineBreak,
    Split,
    Comment(StrTendril),
}

/// The token sink: the pieces, in order.
#[derive(Default)]
struct Reader {
    pieces: RefCell<Vec<Piece>>,
}

impl Reader {
    fn tag(&self, tag: &Tag) {
        let name = &*tag.name;
        let piece = if BLOCKS.contains(&name) {
            Piece::Split
        } else if name == "br" {
            Piece::LineBreak
        } else {
            return;
        };
        self.pieces.borrow_mut().push(piece);
    }
}

impl TokenSink for Reader {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) => {
                self.tag(&tag);
                if tag.kind == TagKind::StartTag
                    && let Some(raw) = raw_state(&tag.name)
                {
                    return raw;
                }
            }
            Token::CharacterTokens(text) => self.pieces.borrow_mut().push(Piece::Text(text)),
            Token::CommentToken(text) => self.pieces.borrow_mut().push(Piece::Comment(text)),
            Token::NullCharacterToken
            | Token::DoctypeToken(_)
            | Token::ParseError(_)
            | Token::EOFToken => {}
        }
        TokenSinkResult::Continue
    }

    /// Every `<![CDATA[` is a section: its text is kept whether the parser
    /// would have read it as one (in SVG or MathML) or not.
    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        true
    }
}

fn pieces(html: &str) -> Vec<Piece> {
    let tokenizer = Tokenizer::new(Reader::default(), TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.pieces.into_inner()
}

/// The text of `html` as paragraphs, with its comments (for those WordPress
/// gives a meaning to: `wp_comment` says whether one ends the paragraph).
pub(crate) fn paragraphs(html: &str, mut wp_comment: impl FnMut(&str) -> bool) -> Vec<Block> {
    let style = Style::default();
    let mut out = Vec::new();
    let mut runs = Runs::default();
    let mut text = String::new();
    let flush = |runs: &mut Runs, out: &mut Vec<Block>| {
        let runs = runs.take();
        if !runs.is_empty() {
            out.push(super::block(BlockKind::Paragraph {
                runs,
                align: None,
                font_size: None,
            }));
        }
    };
    for piece in pieces(html).into_iter().chain([Piece::Split]) {
        match piece {
            // Text comes in pieces: a blank line may span two.
            Piece::Text(t) => text.push_str(&t),
            Piece::Comment(c) => {
                if wp_comment(&c) {
                    add_text(&mut text, &style, &mut runs, &mut out, &flush);
                    flush(&mut runs, &mut out);
                }
            }
            Piece::LineBreak => {
                add_text(&mut text, &style, &mut runs, &mut out, &flush);
                runs.line_break(&style);
            }
            Piece::Split => {
                add_text(&mut text, &style, &mut runs, &mut out, &flush);
                flush(&mut runs, &mut out);
            }
        }
    }
    out
}

/// Add `text` (then clear it) to the paragraph, a blank line ending it.
fn add_text(
    text: &mut String,
    style: &Style,
    runs: &mut Runs,
    out: &mut Vec<Block>,
    flush: &impl Fn(&mut Runs, &mut Vec<Block>),
) {
    let normal = text.replace("\r\n", "\n").replace('\r', "\n");
    text.clear();
    let mut newlines = 0;
    for (i, line) in normal.split('\n').enumerate() {
        if i > 0 {
            newlines += 1;
        }
        if line.trim_matches([' ', '\t', '\x0c']).is_empty() {
            continue;
        }
        if newlines >= 2 {
            flush(runs, out);
        }
        newlines = 0;
        // A single newline is a space.
        runs.text(style, "\n");
        runs.text(style, line);
    }
    // A trailing newline is a space too.
    runs.text(style, "\n");
}

/// The text of `html`, its whitespace collapsed, as one line.
pub(crate) fn plain_text(html: &str) -> String {
    let mut words = Vec::new();
    for piece in pieces(html) {
        match piece {
            Piece::Text(t) => words.push(t),
            Piece::Comment(_) => {}
            Piece::LineBreak | Piece::Split => words.push(StrTendril::from(" ")),
        }
    }
    let joined: String = words.iter().map(|t| &**t).collect();
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}
