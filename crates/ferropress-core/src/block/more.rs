//! The read-more break ([`BlockKind::More`]): where a listing stops showing a post.
//!
//! WordPress authors mark it with `<!--more-->` (the block editor's More block). A
//! listing then shows the post's body up to that point, and a "Continue reading" link
//! to the rest; the post's own page shows the whole body, with an anchor at the break
//! for that link to land on.
//!
//! **Where it may be.** A break is a block at the top level of a body, and a body has
//! at most one: a listing cuts the body between two top-level blocks, so what it shows
//! is whole blocks, every tag closed. A break inside a list, a quote or a layout's
//! cell would cut through the middle of one, so a save refuses it there
//! ([`BlockTree::validate`]), and refuses a second one, naming where each is. A form's
//! body is never listed, so it holds none.
//!
//! **Its link text.** `<!--more Keep reading-->` gives the link its own words. The
//! break keeps them as `text`, plain text on one line ([`is_more_text`]), for the
//! theme to show; `None` leaves the words to the theme.
//!
//! **Not the excerpt.** The break and the author's excerpt are separate, as in
//! WordPress: a listing row carries both, and the theme chooses which it shows.

use super::{Block, BlockKind, BlockTree};

/// The longest a break's link text may be, in characters.
pub const MORE_TEXT_MAX: usize = 120;

/// What a break's link text must be, for an error message.
pub const MORE_TEXT_RULE: &str = "plain text on one line, not blank, with no space at either \
     end, no \"-->\", and at most 120 characters";

/// Whether `text` may be a break's link text: [`MORE_TEXT_RULE`]. It is written inside
/// an HTML comment when the body goes back to WordPress's form, so `-->` would end it.
pub fn is_more_text(text: &str) -> bool {
    !text.is_empty()
        && text.trim() == text
        && text.chars().count() <= MORE_TEXT_MAX
        && !text.chars().any(char::is_control)
        && !text.contains("-->")
}

impl BlockTree {
    /// Where the body's read-more break is: the index in [`Self::blocks`] of its first
    /// top-level [`More`](BlockKind::More) block. `None` when it has none. A tree that
    /// passes [`Self::validate`] has at most one, and none deeper.
    pub fn more_at(&self) -> Option<usize> {
        self.blocks
            .iter()
            .position(|b| matches!(b.kind, BlockKind::More { .. }))
    }

    /// The break's link text, when it has a break that gives one.
    pub fn more_text(&self) -> Option<&str> {
        match &self.blocks[self.more_at()?].kind {
            BlockKind::More { text } => text.as_deref(),
            _ => None,
        }
    }

    /// The body before its read-more break: what a listing shows of it. `None` when it
    /// has no break.
    pub fn lead(&self) -> Option<BlockTree> {
        let at = self.more_at()?;
        Some(BlockTree {
            schema_version: self.schema_version,
            blocks: self.blocks[..at].to_vec(),
        })
    }

    /// Refuse a second top-level break (the first one counts), naming both.
    pub(super) fn validate_one_more(&self) -> crate::error::Result<()> {
        let mut breaks = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b.kind, BlockKind::More { .. }))
            .map(|(i, _)| i);
        if let (Some(first), Some(second)) = (breaks.next(), breaks.next()) {
            return Err(super::validate::invalid(
                &format!("blocks[{second}]"),
                "more",
                format!(
                    "a body has one read-more break, and blocks[{first}] is already one; \
                     remove one of them"
                ),
            ));
        }
        Ok(())
    }
}

impl Block {
    /// A break's own rules: at the top level, outside a form, with no children, and
    /// its link text, when set, [`is_more_text`].
    pub(super) fn validate_more(
        &self,
        path: &str,
        text: Option<&str>,
        nested: bool,
        in_form: bool,
    ) -> crate::error::Result<()> {
        use super::validate::invalid;
        if in_form {
            return Err(invalid(
                path,
                "more",
                "a form's body holds no read-more break".to_owned(),
            ));
        }
        if nested {
            return Err(invalid(
                path,
                "more",
                "a read-more break belongs at the top level of the body, between two blocks, \
                 not inside another block"
                    .to_owned(),
            ));
        }
        if !self.children.is_empty() {
            return Err(invalid(
                path,
                "more",
                "a read-more break holds no children".to_owned(),
            ));
        }
        if let Some(text) = text
            && !is_more_text(text)
        {
            return Err(invalid(
                path,
                "more",
                format!("text {text:?} must be {MORE_TEXT_RULE}"),
            ));
        }
        Ok(())
    }
}

impl BlockKind {
    /// A read-more break whose link text the theme chooses.
    pub fn more() -> BlockKind {
        BlockKind::More { text: None }
    }
}
