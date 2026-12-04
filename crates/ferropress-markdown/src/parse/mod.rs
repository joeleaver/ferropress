//! Markdown → [`BlockTree`]: a strict walk over pulldown-cmark's event stream.
//!
//! The block-level walk lives here; inline content (runs, marks, links, images)
//! is in [`inline`]. Every construct the block model cannot hold is reported as a
//! [`MarkdownError`] at the construct's position rather than dropped.
//!
//! Tables, footnotes and task lists are *enabled* in the parser only so that they
//! are recognised and rejected: left disabled, CommonMark would read them as
//! plain text and an author's table would silently turn into a paragraph of
//! pipes. Strikethrough is enabled because the block model has a strike mark.

mod inline;

use std::iter::Peekable;
use std::ops::Range;

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};
use pulldown_cmark::{
    CodeBlockKind, Event, HeadingLevel, OffsetIter, Options, Parser, Tag, TagEnd,
};

use crate::MarkdownError;
use inline::{Inline, Piece, Stop};

/// Parse CommonMark Markdown into a [`BlockTree`] with fresh block uids.
///
/// Fails on the first construct the block model cannot represent; see the crate
/// docs for the mapping and the list of rejected constructs.
pub fn markdown_to_tree(md: &str) -> Result<BlockTree, MarkdownError> {
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_TASKLISTS;
    let mut cursor = Cursor {
        source: md,
        events: Parser::new_ext(md, options).into_offset_iter().peekable(),
        list_depth: 0,
        link_target_budget: inline::link_target_limit(md.len()),
    };
    let mut blocks = Vec::new();
    while let Some((event, range)) = cursor.next() {
        match event {
            Event::Start(tag) => blocks.extend(cursor.block(tag, range, Ctx::Top)?),
            other => return Err(cursor.unexpected(&other, range)),
        }
    }
    Ok(BlockTree::from_blocks(blocks))
}

/// The container a block sits in; it decides which blocks are allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Top,
    Item,
    Quote,
}

/// How deeply lists may nest. The walk recurses once per list level, so without a
/// bound a short hostile input (`- - - - …`, two bytes a level) overflows the stack
/// and aborts the process. Sixteen levels is far beyond real writing, and keeps every
/// tree this parser builds well inside the 128-level JSON nesting limit the block-tree
/// JSON is read back under (each list level is two JSON levels: object, children).
pub const MAX_LIST_DEPTH: usize = 16;

/// The event stream plus the source text (for error positions).
struct Cursor<'a> {
    source: &'a str,
    events: Peekable<OffsetIter<'a>>,
    /// How many lists enclose the current position.
    list_depth: usize,
    /// How many more bytes of link targets the tree may hold (see
    /// [`inline::link_target_limit`]).
    link_target_budget: usize,
}

impl<'a> Cursor<'a> {
    fn next(&mut self) -> Option<(Event<'a>, Range<usize>)> {
        self.events.next()
    }

    fn peek(&mut self) -> Option<&(Event<'a>, Range<usize>)> {
        self.events.peek()
    }

    fn error(&self, range: &Range<usize>, message: impl Into<String>) -> MarkdownError {
        MarkdownError::at(self.source, range.start, message)
    }

    /// The source text of `range`, shortened for quoting in a message.
    fn excerpt(&self, range: &Range<usize>) -> String {
        let text = self.source.get(range.clone()).unwrap_or_default().trim();
        let first_line = text.lines().next().unwrap_or_default();
        let mut excerpt: String = first_line.chars().take(40).collect();
        if excerpt.len() < text.len() {
            excerpt.push('…');
        }
        excerpt
    }

    /// The error for an event that has no place where it occurred.
    fn unexpected(&self, event: &Event<'_>, range: Range<usize>) -> MarkdownError {
        let message = match event {
            Event::Start(tag) => unsupported_tag(tag),
            Event::Html(_) | Event::InlineHtml(_) => format!(
                "raw HTML (`{}`) is not supported; write the content as Markdown, or edit the \
                 post's block JSON for anything Markdown can't express",
                self.excerpt(&range)
            ),
            Event::FootnoteReference(_) => {
                "footnotes are not supported; Ferropress has no footnote block".to_owned()
            }
            Event::Rule => "horizontal rules (`---`, `***`, `___`) are not supported; Ferropress \
                            has no divider block"
                .to_owned(),
            Event::TaskListMarker(_) => "task-list checkboxes (`- [ ]`, `- [x]`) are not \
                                         supported; use a plain list item"
                .to_owned(),
            Event::InlineMath(_) | Event::DisplayMath(_) => "math is not supported".to_owned(),
            Event::End(_)
            | Event::Text(_)
            | Event::Code(_)
            | Event::SoftBreak
            | Event::HardBreak => format!("unexpected content `{}`", self.excerpt(&range)),
        };
        self.error(&range, message)
    }

    /// Parse the block that `tag` opened, in container `ctx`. Most blocks become
    /// one `Block`; a blockquote becomes one `Quote` per paragraph.
    fn block(
        &mut self,
        tag: Tag<'a>,
        range: Range<usize>,
        ctx: Ctx,
    ) -> Result<Vec<Block>, MarkdownError> {
        match tag {
            Tag::Paragraph => {
                let content = self.inline(Stop::At(TagEnd::Paragraph))?;
                Ok(vec![self.paragraph(content, &range)?])
            }
            Tag::Heading { level, .. } => {
                if ctx != Ctx::Top {
                    return Err(self.error(&range, nested_heading_message(ctx)));
                }
                let content = self.inline(Stop::At(TagEnd::Heading(level)))?;
                let runs = self.runs_only(content, "a heading")?;
                Ok(vec![new_block(
                    BlockKind::Heading {
                        level: heading_level(level),
                        runs,
                    },
                    Vec::new(),
                )])
            }
            Tag::BlockQuote(_) => {
                if ctx == Ctx::Quote {
                    return Err(self.error(
                        &range,
                        "a blockquote inside a blockquote is not supported; Ferropress quotes \
                         hold plain paragraphs only",
                    ));
                }
                self.blockquote()
            }
            Tag::CodeBlock(kind) => {
                if ctx == Ctx::Quote {
                    return Err(self.error(&range, quote_content_message("a code block")));
                }
                Ok(vec![self.code_block(kind)])
            }
            Tag::List(start) => {
                if ctx == Ctx::Quote {
                    return Err(self.error(&range, quote_content_message("a list")));
                }
                if self.list_depth >= MAX_LIST_DEPTH {
                    return Err(self.error(
                        &range,
                        format!("lists nest at most {MAX_LIST_DEPTH} levels deep"),
                    ));
                }
                if let Some(start) = start.filter(|&n| n != 1) {
                    return Err(self.error(
                        &range,
                        format!(
                            "this ordered list starts at {start}, but Ferropress numbers every \
                             ordered list from 1; renumber it to start at 1"
                        ),
                    ));
                }
                Ok(vec![self.list(start.is_some())?])
            }
            other => Err(self.error(&range, unsupported_tag(&other))),
        }
    }

    /// A paragraph's inline content as a block: a `Paragraph`, or an `Image` when
    /// the paragraph is exactly one image. (A blockquote's paragraphs take
    /// [`Cursor::runs_only`] instead.)
    fn paragraph(&mut self, content: Inline, range: &Range<usize>) -> Result<Block, MarkdownError> {
        let image_count = content
            .pieces
            .iter()
            .filter(|p| matches!(p, Piece::Image { .. }))
            .count();
        if image_count == 0 {
            return Ok(new_block(
                BlockKind::Paragraph {
                    runs: self.runs(content)?,
                },
                Vec::new(),
            ));
        }
        if let [Piece::Image { media, alt, .. }] = content.pieces.as_slice() {
            return Ok(new_block(
                BlockKind::Image {
                    media: media.clone(),
                    alt: alt.clone(),
                },
                Vec::new(),
            ));
        }
        Err(self.error(
            range,
            "an image must be in a paragraph of its own (a blank line before and after it), \
             not inline with text or other images; Ferropress images are blocks",
        ))
    }

    /// The runs of inline content that must not hold an image (`place` names the
    /// container for the message).
    fn runs_only(&mut self, content: Inline, place: &str) -> Result<Vec<InlineRun>, MarkdownError> {
        if let Some(Piece::Image { range, .. }) = content
            .pieces
            .iter()
            .find(|p| matches!(p, Piece::Image { .. }))
        {
            return Err(self.error(
                range,
                format!(
                    "images are not allowed inside {place}; put the image in a paragraph of its \
                     own"
                ),
            ));
        }
        self.runs(content)
    }

    /// A blockquote (its start already consumed): one `Quote` per paragraph, or a
    /// single empty `Quote` for an empty blockquote.
    fn blockquote(&mut self) -> Result<Vec<Block>, MarkdownError> {
        let mut quotes = Vec::new();
        while let Some((event, range)) = self.next() {
            match event {
                Event::End(TagEnd::BlockQuote(_)) => break,
                Event::Start(Tag::Paragraph) => {
                    let content = self.inline(Stop::At(TagEnd::Paragraph))?;
                    let runs = self.runs_only(content, "a blockquote")?;
                    quotes.push(new_block(BlockKind::Quote { runs }, Vec::new()));
                }
                Event::Start(tag) => {
                    quotes.extend(self.block(tag, range, Ctx::Quote)?);
                }
                other => return Err(self.unexpected(&other, range)),
            }
        }
        if quotes.is_empty() {
            quotes.push(new_block(BlockKind::Quote { runs: Vec::new() }, Vec::new()));
        }
        Ok(quotes)
    }

    /// A code block (its start already consumed). The language is the first word
    /// of a fenced block's info string; the source loses the block's final newline.
    fn code_block(&mut self, kind: CodeBlockKind<'a>) -> Block {
        let language = match kind {
            CodeBlockKind::Fenced(info) => info.split_whitespace().next().map(str::to_owned),
            CodeBlockKind::Indented => None,
        };
        let mut source = String::new();
        while let Some((event, _)) = self.next() {
            match event {
                Event::Text(text) => source.push_str(&text),
                Event::End(TagEnd::CodeBlock) => break,
                // A code block's content is only ever text.
                _ => {}
            }
        }
        if source.ends_with('\n') {
            source.pop();
        }
        new_block(BlockKind::Code { language, source }, Vec::new())
    }

    /// A list (its start already consumed): each item's blocks become children.
    fn list(&mut self, ordered: bool) -> Result<Block, MarkdownError> {
        self.list_depth += 1;
        let list = self.list_items(ordered);
        self.list_depth -= 1;
        list
    }

    /// The items of a list whose depth [`Self::list`] has already counted.
    fn list_items(&mut self, ordered: bool) -> Result<Block, MarkdownError> {
        let mut children = Vec::new();
        while let Some((event, range)) = self.next() {
            match event {
                Event::Start(Tag::Item) => children.extend(self.item(&range)?),
                Event::End(TagEnd::List(_)) => break,
                other => return Err(self.unexpected(&other, range)),
            }
        }
        Ok(new_block(BlockKind::List { ordered }, children))
    }

    /// One list item (its start already consumed) as the list children it stands
    /// for: one block, one nested list, or one block followed by one nested list.
    fn item(&mut self, item_range: &Range<usize>) -> Result<Vec<Block>, MarkdownError> {
        let mut blocks = Vec::new();
        while let Some((event, _)) = self.peek() {
            match event {
                Event::End(TagEnd::Item) => {
                    self.next();
                    break;
                }
                Event::Start(tag) if !inline::is_inline_tag(tag) => {
                    let Some((Event::Start(tag), range)) = self.next() else {
                        unreachable!("peeked a start tag")
                    };
                    blocks.extend(self.block(tag, range, Ctx::Item)?);
                }
                Event::TaskListMarker(_) => {
                    let Some((event, range)) = self.next() else {
                        unreachable!("peeked an event")
                    };
                    return Err(self.unexpected(&event, range));
                }
                // A tight item's text comes without a paragraph around it.
                _ => {
                    let start = self.peek().map_or(item_range.clone(), |(_, r)| r.clone());
                    let content = self.inline(Stop::BeforeBlock)?;
                    blocks.push(self.paragraph(content, &start)?);
                }
            }
        }
        let shape_ok = match blocks.as_slice() {
            [] | [_] => true,
            [first, second] => !is_list(first) && is_list(second),
            _ => false,
        };
        if !shape_ok {
            return Err(self.error(
                item_range,
                "a list item can hold one paragraph, image, code block or one-paragraph quote, \
                 optionally followed by one nested list (Ferropress renders each block of a \
                 list as its own item); move the extra content into its own list item",
            ));
        }
        if blocks.is_empty() {
            blocks.push(new_block(
                BlockKind::Paragraph { runs: Vec::new() },
                Vec::new(),
            ));
        }
        Ok(blocks)
    }
}

fn is_list(block: &Block) -> bool {
    matches!(block.kind, BlockKind::List { .. })
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn nested_heading_message(ctx: Ctx) -> &'static str {
    match ctx {
        Ctx::Item => {
            "a heading inside a list item is not supported; move the heading out of the list"
        }
        Ctx::Quote | Ctx::Top => {
            "a heading inside a blockquote is not supported; Ferropress quotes hold plain \
             paragraphs only"
        }
    }
}

fn quote_content_message(what: &str) -> String {
    format!(
        "{what} inside a blockquote is not supported; Ferropress quotes hold plain paragraphs \
         only, so end the quote before it"
    )
}

/// The message for a block or inline tag the block model has no place for.
fn unsupported_tag(tag: &Tag<'_>) -> String {
    match tag {
        Tag::Table(_) | Tag::TableHead | Tag::TableRow | Tag::TableCell => {
            "tables are not supported; Ferropress has no table block".to_owned()
        }
        Tag::FootnoteDefinition(_) => {
            "footnotes are not supported; Ferropress has no footnote block".to_owned()
        }
        Tag::HtmlBlock => "raw HTML is not supported; write the content as Markdown, or edit the \
                           post's block JSON for anything Markdown can't express"
            .to_owned(),
        Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {
            "definition lists are not supported".to_owned()
        }
        Tag::MetadataBlock(_) => "metadata blocks are not supported".to_owned(),
        Tag::Superscript | Tag::Subscript => {
            "superscript and subscript are not supported".to_owned()
        }
        Tag::Heading { .. } => nested_heading_message(Ctx::Item).to_owned(),
        Tag::Paragraph
        | Tag::BlockQuote(_)
        | Tag::CodeBlock(_)
        | Tag::List(_)
        | Tag::Item
        | Tag::Emphasis
        | Tag::Strong
        | Tag::Strikethrough
        | Tag::Link { .. }
        | Tag::Image { .. } => "this construct is not allowed here".to_owned(),
    }
}

/// A block with a fresh v4 uid (parsed content has no prior identity).
fn new_block(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: uuid::Uuid::new_v4().to_string(),
        kind,
        children,
    }
}
