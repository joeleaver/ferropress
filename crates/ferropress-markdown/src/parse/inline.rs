//! Inline content: text runs with marks and links, and images.
//!
//! Emphasis, strong, strikethrough and links nest as a stack while the walk
//! goes; each text event becomes a run carrying the marks and the innermost link
//! open at that point. Images are collected separately as [`Piece::Image`] so the
//! block level can decide whether the paragraph *is* an image block or misuses an
//! inline image.
//!
//! # Cost
//!
//! Every input must parse in time and memory linear in its length, so no step may
//! do work that scales with anything but the event it handles. Two things make
//! that take care:
//!
//! - A link's target is stored once, in [`Inline::links`], and runs refer to it by
//!   index. Copying it onto every text, soft-break and hard-break event made
//!   `[` + `a⏎`×n + `](` + n bytes + `)` quadratic (480 KB took 84 s and 42 GB).
//!   The target is copied onto a block's runs only once per *merged* run, in
//!   [`Cursor::runs`].
//! - Even once per merged run, a link whose text changes formatting k times
//!   stores its target k times: the block model keeps an `href` on every run.
//!   That is the model's own size, not the parser's work, but a hostile input
//!   (`[*a*b*a*b…](` + a long target + `)`) can make it quadratic in the input.
//!   So the targets a tree holds are bounded by [`link_target_limit`], and past it
//!   the parse fails, as pulldown-cmark bounds the targets it copies for
//!   reference links.

use std::ops::Range;

use ferropress_core::{InlineRun, media_token_from_url};
use pulldown_cmark::{Event, LinkType, Tag, TagEnd};

use super::Cursor;
use crate::MarkdownError;
use crate::marks::Mark;

/// The bytes of link targets a tree parsed from `source_len` bytes of Markdown may
/// hold, counting each run's copy: eight per input byte, and at least 8 MiB. Real
/// writing stays far below either (a link's target is stored once per formatting
/// change inside its text), and the floor admits any tree whose JSON fits a body
/// limit in the low megabytes, so reading such a tree back never fails on it.
pub(super) fn link_target_limit(source_len: usize) -> usize {
    source_len.saturating_mul(8).max(8 << 20)
}

/// The inline content of one block: its pieces, and the targets of the links
/// they refer to.
#[derive(Default)]
pub(super) struct Inline {
    pub(super) pieces: Vec<Piece>,
    links: Vec<Link>,
}

/// One link of the inline content: its target, and where it starts (for errors).
struct Link {
    href: String,
    start: usize,
}

/// One item of inline content.
pub(super) enum Piece {
    Run(Run),
    Image {
        media: String,
        alt: String,
        range: Range<usize>,
    },
}

/// A text run before it becomes an [`InlineRun`]: its marks as a bit set (see [`bit`]) and
/// its link as an index into [`Inline::links`].
pub(super) struct Run {
    text: String,
    marks: u8,
    link: Option<usize>,
}

/// The bit of `mark` in a run's mark set.
fn bit(mark: Mark) -> u8 {
    1 << (mark as u8)
}

/// The stored mark names of a mark set, in canonical order.
fn bits_to_names(marks: u8) -> Vec<String> {
    [Mark::Bold, Mark::Italic, Mark::Strike, Mark::Code]
        .into_iter()
        .filter(|&mark| marks & bit(mark) != 0)
        .map(|mark| mark.name().to_owned())
        .collect()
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
    Link,
}

/// The inline containers open at the walk's position. Besides the stack (to know
/// what each end tag closes) it keeps a count per mark and the open links' indices,
/// so a text run reads its marks and link in constant time. Rescanning the stack
/// per run instead made `*a *a *a … x***…` quadratic: 2 MiB of it took minutes.
#[derive(Default)]
struct Open {
    frames: Vec<Frame>,
    /// How many frames of each mark are open, indexed by [`mark_slot`].
    counts: [usize; 3],
    /// The open links, as indices into [`Inline::links`], innermost last.
    links: Vec<usize>,
}

impl Open {
    fn push_mark(&mut self, mark: Mark) {
        self.counts[mark_slot(mark)] += 1;
        self.frames.push(Frame::Mark(mark));
    }

    fn push_link(&mut self, link: usize) {
        self.links.push(link);
        self.frames.push(Frame::Link);
    }

    fn pop(&mut self) {
        match self.frames.pop() {
            Some(Frame::Mark(mark)) => self.counts[mark_slot(mark)] -= 1,
            Some(Frame::Link) => {
                self.links.pop();
            }
            None => {}
        }
    }

    fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The marks and link a run of text has at this point (plus the code mark for
    /// a code span).
    fn style(&self, code: bool) -> (u8, Option<usize>) {
        let mut marks = 0;
        for mark in [Mark::Bold, Mark::Italic, Mark::Strike] {
            if self.counts[mark_slot(mark)] > 0 {
                marks |= bit(mark);
            }
        }
        if code {
            marks |= bit(Mark::Code);
        }
        (marks, self.links.last().copied())
    }
}

impl Inline {
    /// Add `text` with the style the open containers give it. It joins the last
    /// run when both are non-empty and styled alike (the same link, not merely an
    /// equal target), so a long stretch of text and line breaks is one run, not
    /// one per event. Empty runs stay, so [`Cursor::paragraph`] still sees them.
    fn text(&mut self, open: &Open, text: &str, code: bool) {
        let (marks, link) = open.style(code);
        if let Some(Piece::Run(last)) = self.pieces.last_mut()
            && !last.text.is_empty()
            && !text.is_empty()
            && last.marks == marks
            && last.link == link
        {
            last.text.push_str(text);
            return;
        }
        self.pieces.push(Piece::Run(Run {
            text: text.to_owned(),
            marks,
            link,
        }));
    }
}

/// The slot of a mark an emphasis-like tag opens, in [`Open::counts`]. Code is a
/// span, never an open container.
fn mark_slot(mark: Mark) -> usize {
    match mark {
        Mark::Bold => 0,
        Mark::Italic => 1,
        Mark::Strike => 2,
        Mark::Code => unreachable!("code is a span, not an open container"),
    }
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

impl<'a> Cursor<'a> {
    /// The runs of `inline` (whose images the caller has already dealt with; they
    /// are skipped), with empty runs dropped and adjacent runs of equal marks and
    /// href merged. Each merged run with a link takes its own copy of the target,
    /// counted against [`Cursor::link_target_budget`].
    ///
    /// Two neighbours share a link index or compare their targets; the comparison
    /// happens only where the link changes, at most twice per link in the source,
    /// so it costs no more than reading the targets once.
    pub(super) fn runs(&mut self, inline: Inline) -> Result<Vec<InlineRun>, MarkdownError> {
        let Inline { pieces, links } = inline;
        let mut runs: Vec<InlineRun> = Vec::new();
        let mut last: Option<(u8, Option<usize>)> = None;
        for piece in pieces {
            let Piece::Run(run) = piece else { continue };
            if run.text.is_empty() {
                continue;
            }
            let href = |link: Option<usize>| link.and_then(|i| links.get(i)).map(|l| &l.href);
            let joins = last.is_some_and(|(marks, link)| {
                marks == run.marks && (link == run.link || href(link) == href(run.link))
            });
            match runs.last_mut() {
                Some(previous) if joins => previous.text.push_str(&run.text),
                _ => {
                    let href = match run.link.and_then(|i| links.get(i)) {
                        Some(link) => Some(self.copy_target(link)?),
                        None => None,
                    };
                    runs.push(InlineRun {
                        text: run.text,
                        marks: bits_to_names(run.marks),
                        href,
                    });
                }
            }
            last = Some((run.marks, run.link));
        }
        Ok(runs)
    }

    /// A copy of `link`'s target for one more run, or an error once the tree's
    /// targets would pass [`link_target_limit`].
    fn copy_target(&mut self, link: &Link) -> Result<String, MarkdownError> {
        match self.link_target_budget.checked_sub(link.href.len()) {
            Some(left) => {
                self.link_target_budget = left;
                Ok(link.href.clone())
            }
            None => Err(MarkdownError::at(
                self.source,
                link.start,
                format!(
                    "the links in this Markdown repeat their targets too much: a link's target \
                     is stored once for each differently formatted part of its text, and \
                     together they would pass {} bytes; shorten the link targets, or the \
                     formatting changes inside the links",
                    link_target_limit(self.source.len())
                ),
            )),
        }
    }

    /// Parse inline content up to `stop`.
    pub(super) fn inline(&mut self, stop: Stop) -> Result<Inline, MarkdownError> {
        let mut inline = Inline::default();
        let mut open = Open::default();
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
                Event::Text(text) => inline.text(&open, &text, false),
                Event::Code(text) => inline.text(&open, &text, true),
                Event::SoftBreak => inline.text(&open, " ", false),
                Event::HardBreak => inline.text(&open, "\n", false),
                Event::Start(Tag::Emphasis) => open.push_mark(Mark::Italic),
                Event::Start(Tag::Strong) => open.push_mark(Mark::Bold),
                Event::Start(Tag::Strikethrough) => open.push_mark(Mark::Strike),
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
                    // One copy per link in the source: an inline link's target is in
                    // the source, and pulldown-cmark bounds the bytes reference links
                    // expand to by the source's length.
                    let href = match link_type {
                        LinkType::Email => format!("mailto:{dest_url}"),
                        _ => dest_url.into_string(),
                    };
                    open.push_link(inline.links.len());
                    inline.links.push(Link {
                        href,
                        start: range.start,
                    });
                }
                Event::End(
                    TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
                ) => open.pop(),
                Event::Start(Tag::Image {
                    dest_url, title, ..
                }) => {
                    if !open.is_empty() {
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
                    inline.pieces.push(Piece::Image { media, alt, range });
                }
                Event::End(end) if matches!(stop, Stop::At(want) if want == end) => break,
                other => return Err(self.unexpected(&other, range)),
            }
        }
        Ok(inline)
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
