//! WordPress's read-more break: `<!--more-->` in a body's HTML (optionally with its own
//! link text, `<!--more Keep reading-->`) and the `core/more` block, kept as Ferropress's
//! break ([`BlockKind::More`]).
//!
//! A body keeps one break, between two of its top-level blocks. One met in running text
//! at the top of the body ends the paragraph there: the text before it is the
//! paragraph before the break, the text after it the one after, as a listing shows the
//! post. One anywhere else (in a list, a quote, a layout's column, a caption, a heading),
//! a second one, or one in a comment's text is removed and reported, as `more_dropped`;
//! [`Converter::settle_more`] makes sure of it once the body is converted.
//!
//! `<!--noteaser-->` (hide the part before the break on the post's own page) has no
//! Ferropress meaning: the post's page always shows its whole body. It is reported, as
//! `more_noteaser_dropped`.

use ferropress_core::{Block, BlockKind, is_more_text};

use super::gutenberg::GBlock;
use super::html::{Flow, TextKind};
use super::{Converter, block, parse};
use crate::report::{Issue, Level};

/// The code a removed break is reported under.
pub(crate) const MORE_DROPPED: &str = "more_dropped";

impl Converter<'_, '_> {
    /// A `<!--more…-->` comment (`rest`: what follows the word) met in `f`: the break,
    /// where a body keeps it, ending the text in hand; else reported.
    pub(super) fn more_comment(&mut self, rest: &str, f: &mut Flow) {
        if self.breaks && f.top && !f.pre && f.kind == TextKind::Paragraph && self.layouts == 0 {
            self.flush(f);
            let text = self.more_text(&parse::plain_text(rest));
            f.out.push(block(BlockKind::More { text }));
        } else {
            self.more_dropped(1);
        }
    }

    /// `core/more`: the break, its `customText` its link text, where a body keeps it.
    pub(super) fn more_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        if b.attrs.get("noTeaser").and_then(|v| v.as_bool()) == Some(true) {
            self.noteaser();
        }
        if self.breaks && self.layouts == 0 {
            // Tags in it are not words, as WordPress strips them.
            let written = parse::plain_text(b.attr_str("customText").unwrap_or_default());
            let text = self.more_text(&written);
            out.push(block(BlockKind::More { text }));
        } else {
            self.more_dropped(1);
        }
    }

    /// A break's own link text, from what the author wrote: `None` for none, or for text
    /// a break can't keep (reported, the theme's words showing in its place).
    fn more_text(&mut self, written: &str) -> Option<String> {
        let text = written.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            None
        } else if is_more_text(&text) {
            Some(text)
        } else {
            self.issue(
                Issue::new(
                    Level::Note,
                    "more_text_dropped",
                    format!(
                        "the read-more break's own link text was not kept (it is at most {} \
                         characters of plain text); the theme's words show in its place",
                        ferropress_core::MORE_TEXT_MAX
                    ),
                )
                .with_detail(written),
            );
            None
        }
    }

    /// Report `count` breaks removed.
    pub(super) fn more_dropped(&mut self, count: usize) {
        for _ in 0..count {
            self.issue(Issue::new(
                Level::Note,
                MORE_DROPPED,
                "a read-more break (<!--more-->) was removed: a post keeps one, between two of \
                 its top-level blocks, and this one was a second, or inside another block (a \
                 list, quote, column, caption or heading), or in a comment",
            ));
        }
    }

    /// Report `<!--noteaser-->`.
    pub(super) fn noteaser(&mut self) {
        self.issue(Issue::new(
            Level::Note,
            "more_noteaser_dropped",
            "\"no teaser\" (<!--noteaser-->) was not kept: a post's own page shows its whole \
             body, the part before the read-more break included",
        ));
    }

    /// Keep the body's first top-level break; remove (and report) any other, at the top
    /// level or inside another block, and every one where no break is kept.
    pub(super) fn settle_more(&mut self, blocks: &mut Vec<Block>) {
        let mut kept = !self.breaks;
        let mut dropped = 0;
        blocks.retain(|b| {
            if !matches!(b.kind, BlockKind::More { .. }) {
                true
            } else if kept {
                dropped += 1;
                false
            } else {
                kept = true;
                true
            }
        });
        for b in blocks.iter_mut() {
            dropped += drop_nested(&mut b.children);
        }
        self.more_dropped(dropped);
    }
}

/// Remove every break in `blocks` and what they hold; how many there were.
fn drop_nested(blocks: &mut Vec<Block>) -> usize {
    let before = blocks.len();
    blocks.retain(|b| !matches!(b.kind, BlockKind::More { .. }));
    let mut dropped = before - blocks.len();
    for b in blocks.iter_mut() {
        dropped += drop_nested(&mut b.children);
    }
    dropped
}
