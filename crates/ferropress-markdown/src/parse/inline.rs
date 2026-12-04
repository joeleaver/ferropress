//! Inline content: text runs with marks and links, and images.
//!
//! Emphasis, strong, strikethrough and links nest as a stack while the walk
//! goes; each text event becomes a run carrying the marks and the innermost link
//! open at that point. Images are collected separately as [`Piece::Image`] so the
//! block level can decide whether the paragraph *is* an image block or misuses an
//! inline image.

use std::ops::Range;

use ferropress_core::{InlineRun, media_token_from_url};
use pulldown_cmark::{Event, LinkType, Tag, TagEnd};

use super::Cursor;
use crate::MarkdownError;
use crate::marks::{self, Mark};

/// One item of inline content.
pub(super) enum Piece {
    Run(InlineRun),
    Image {
        media: String,
        alt: String,
        range: Range<usize>,
    },
}

/// Where inline content ends.
#[derive(Clone, Copy)]
pub(super) enum Stop {
    /// At this end tag, which is consumed.
    At(TagEnd),
    /// Before the next block-level start or the end of the list item (a tight
    /// list item's text has no paragraph around it). Nothing is consumed.
    BeforeBlock,
}

/// An open inline container.
enum Frame {
    Mark(Mark),
    Link(String),
}

/// Whether `tag` opens inline content (rather than a block).
pub(super) fn is_inline_tag(tag: &Tag<'_>) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

/// The runs of `pieces` (which must hold no image), with empty runs dropped and
/// adjacent runs of equal marks and href merged.
pub(super) fn merge(pieces: Vec<Piece>) -> Vec<InlineRun> {
    let mut runs: Vec<InlineRun> = Vec::new();
    for piece in pieces {
        let Piece::Run(run) = piece else { continue };
        if run.text.is_empty() {
            continue;
        }
        match runs.last_mut() {
            Some(last) if last.marks == run.marks && last.href == run.href => {
                last.text.push_str(&run.text);
            }
            _ => runs.push(run),
        }
    }
    runs
}

impl<'a> Cursor<'a> {
    /// Parse inline content up to `stop`.
    pub(super) fn inline(&mut self, stop: Stop) -> Result<Vec<Piece>, MarkdownError> {
        let mut pieces = Vec::new();
        let mut stack: Vec<Frame> = Vec::new();
        loop {
            if let Stop::BeforeBlock = stop {
                match self.peek() {
                    None | Some((Event::End(TagEnd::Item), _)) => break,
                    Some((Event::Start(tag), _)) if !is_inline_tag(tag) => break,
                    Some(_) => {}
                }
            }
            let Some((event, range)) = self.next() else {
                break;
            };
            match event {
                Event::Text(text) => pieces.push(run(&text, &stack, false)),
                Event::Code(text) => pieces.push(run(&text, &stack, true)),
                Event::SoftBreak => pieces.push(run(" ", &stack, false)),
                Event::HardBreak => pieces.push(run("\n", &stack, false)),
                Event::Start(Tag::Emphasis) => stack.push(Frame::Mark(Mark::Italic)),
                Event::Start(Tag::Strong) => stack.push(Frame::Mark(Mark::Bold)),
                Event::Start(Tag::Strikethrough) => stack.push(Frame::Mark(Mark::Strike)),
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    ..
                }) => {
                    if !title.is_empty() {
                        return Err(self.error(
                            &range,
                            format!(
                                "link titles are not supported; remove the quoted title \
                                 (\"{title}\") from the link"
                            ),
                        ));
                    }
                    let href = match link_type {
                        LinkType::Email => format!("mailto:{dest_url}"),
                        _ => dest_url.into_string(),
                    };
                    stack.push(Frame::Link(href));
                }
                Event::End(
                    TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
                ) => {
                    stack.pop();
                }
                Event::Start(Tag::Image {
                    dest_url, title, ..
                }) => {
                    if !stack.is_empty() {
                        return Err(self.error(
                            &range,
                            "an image can't be inside a link or emphasis; put the image in a \
                             paragraph of its own",
                        ));
                    }
                    if !title.is_empty() {
                        return Err(self.error(
                            &range,
                            format!(
                                "image titles are not supported; remove the quoted title \
                                 (\"{title}\") from the image"
                            ),
                        ));
                    }
                    let Some(media) = media_token_from_url(&dest_url) else {
                        return Err(self.error(
                            &range,
                            format!(
                                "the image URL `{dest_url}` is not a Ferropress media \
                                 reference; upload the image as media first, then reference \
                                 it as `![alt text](/media/<uuid>)`"
                            ),
                        ));
                    };
                    let media = media.to_owned();
                    let alt = self.image_alt()?;
                    pieces.push(Piece::Image { media, alt, range });
                }
                Event::End(end) if matches!(stop, Stop::At(want) if want == end) => break,
                other => return Err(self.unexpected(&other, range)),
            }
        }
        Ok(pieces)
    }

    /// The alt text of an image (its start already consumed): the plain text of
    /// its description, with emphasis and links flattened as CommonMark does.
    fn image_alt(&mut self) -> Result<String, MarkdownError> {
        let mut alt = String::new();
        let mut depth = 0usize;
        while let Some((event, range)) = self.next() {
            match event {
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::SoftBreak => alt.push(' '),
                Event::HardBreak => alt.push('\n'),
                Event::Start(Tag::Image { .. }) => depth += 1,
                Event::End(TagEnd::Image) if depth == 0 => break,
                Event::End(TagEnd::Image) => depth -= 1,
                Event::Start(
                    Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. },
                )
                | Event::End(
                    TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
                ) => {}
                other => return Err(self.unexpected(&other, range)),
            }
        }
        Ok(alt)
    }
}

/// A run of `text` under the open frames (plus the code mark for a code span).
fn run(text: &str, stack: &[Frame], code: bool) -> Piece {
    let mut found: Vec<Mark> = stack
        .iter()
        .filter_map(|frame| match frame {
            Frame::Mark(mark) => Some(*mark),
            Frame::Link(_) => None,
        })
        .collect();
    if code {
        found.push(Mark::Code);
    }
    let href = stack.iter().rev().find_map(|frame| match frame {
        Frame::Link(href) => Some(href.clone()),
        Frame::Mark(_) => None,
    });
    Piece::Run(InlineRun {
        text: text.to_owned(),
        marks: marks::names(&found),
        href,
    })
}
