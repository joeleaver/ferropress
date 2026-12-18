//! **Markdown in and out**, in the admin editor's own dialect (feature `markdown`).
//!
//! A body goes through the same seam the editor uses: [`BlockTree`] ⇄ editor
//! document ([`crate::block_tree_to_doc`] / [`crate::doc_to_block_tree`]), and
//! rinch-editor-core's Markdown I/O for the document. So Markdown an agent writes
//! reads exactly as the same text typed into the editor would, and there is one
//! dialect to document: CommonMark with GFM strikethrough, `<u>…</u>` for underline,
//! and `\` + newline (or `<br>`) for a line break. Embeds and plugin blocks are fenced
//! code blocks whose language is `fp:embed` / `fp:custom`, holding the block as JSON,
//! as the editor parks them; keep one as it is and the block is kept. The read-more break
//! is a fenced block in the `fp:more` language holding its link text, or nothing for the
//! theme's words.
//!
//! * **In** ([`markdown_to_block_tree`]) is strict. rinch's strict reader refuses
//!   what it would drop (raw HTML, footnotes, unsafe URLs, …) with the line. Then
//!   whatever it accepts that a block tree can't hold — tables,
//!   task lists, highlight, a colour that is no text colour, a list item of two paragraphs, an image inside
//!   text — is refused too, naming the block, rather than being dropped or reshaped
//!   on the way into the tree ([`unkept`]).
//! * **Out** ([`block_tree_to_markdown`]) never fails, and says what the Markdown
//!   doesn't carry. rinch's writer reports nothing it leaves out (leading spaces, an
//!   empty paragraph), so the written Markdown is read back with the same strict
//!   reader and compared with the tree, block by block ([`losses`]). The read is
//!   linear in the Markdown, and the Markdown in the tree.
//!
//! Both directions cost time and memory linear in their input, but for one thing
//! the editor document can't hold compactly: a link's target copied onto every
//! piece of text inside it. That is bounded ([`MAX_REPEATED_BYTES`]): Markdown
//! over it is refused, and a tree over it isn't written as Markdown.

mod budget;
mod canon_json;
#[cfg(test)]
mod code_tests;
#[cfg(test)]
mod color_tests;
mod losses;
#[cfg(test)]
mod more_tests;
#[cfg(test)]
mod tests;
mod unkept;

use std::fmt;

use ferropress_core::block::BlockTree;
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::DocNode;
use rinch_editor_core::serialize::markdown::{
    MarkdownError, doc_from_markdown_strict, doc_to_markdown,
};

use crate::{block_tree_to_doc, doc_to_block_tree};

pub use budget::MAX_REPEATED_BYTES;

/// The Markdown form of a tree, and what it leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownOut {
    /// The Markdown.
    pub markdown: String,
    /// True when reading `markdown` back gives the tree (up to block uids, and the
    /// spelling of marks: `strong` is `bold`).
    pub complete: bool,
    /// One entry per block the Markdown doesn't carry exactly, starting with where
    /// it is (`block 3 > item 2: …`). Empty exactly when `complete`.
    pub omits: Vec<String>,
}

/// Why [`markdown_to_block_tree`] refused its input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownInError {
    /// rinch's reader refused a construct (raw HTML, a footnote, an unsafe URL, …).
    Unsupported {
        /// Its 1-based line.
        line: usize,
        /// What it is ("inline HTML").
        construct: String,
        /// Its source text (at most 80 characters).
        source: String,
    },
    /// The Markdown is valid, but a block tree has no place for something in it.
    Unkept {
        /// Where: `block 3 > item 2`.
        at: String,
        /// What, and what to do instead.
        what: String,
    },
    /// Links repeat their targets too often: each piece of text inside a link (one
    /// per line break or formatting change) keeps a copy of its target.
    Repeats {
        /// Bytes of copies beyond what the Markdown spells out.
        bytes: usize,
    },
    /// The document could not be built (it failed the editor schema).
    Invalid(String),
}

impl fmt::Display for MarkdownInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MarkdownInError::Unsupported {
                line,
                construct,
                source,
            } => write!(f, "line {line}: {construct} is not supported: {source}"),
            MarkdownInError::Unkept { at, what } => write!(f, "{at}: {what}"),
            MarkdownInError::Repeats { bytes } => write!(
                f,
                "links repeat their targets too often: every line and formatting change \
                 inside a link keeps a copy of its target, {bytes} bytes of copies here, and \
                 the most is {MAX_REPEATED_BYTES}; shorten the link's text or its target"
            ),
            MarkdownInError::Invalid(e) => write!(f, "the Markdown can't be read: {e}"),
        }
    }
}

impl std::error::Error for MarkdownInError {}

impl From<MarkdownError> for MarkdownInError {
    fn from(e: MarkdownError) -> Self {
        match e {
            MarkdownError::Unsupported {
                construct,
                line,
                source,
            } => MarkdownInError::Unsupported {
                line,
                construct: construct.name().to_owned(),
                source,
            },
            MarkdownError::Invalid(e) => MarkdownInError::Invalid(e.to_string()),
        }
    }
}

/// Read Markdown as a block tree (fresh block uids), refusing anything the tree
/// can't hold exactly; see the module docs.
pub fn markdown_to_block_tree(md: &str) -> Result<BlockTree, MarkdownInError> {
    let schema = Schema::starter_kit();
    let node = doc_from_markdown_strict(&schema, md)?;
    // Before anything copies the marks out of rinch's shared form.
    let marks = budget::node_mark_bytes(&node);
    if marks > MAX_REPEATED_BYTES.saturating_add(md.len()) {
        return Err(MarkdownInError::Repeats {
            bytes: marks - md.len(),
        });
    }
    let doc = node
        .to_doc()
        .map_err(|e| MarkdownInError::Invalid(e.to_string()))?;
    let tree = doc_to_block_tree(&doc);
    // What the tree gives back, in the reader's canonical form, must be what was read.
    let kept = canonical(&schema, &block_tree_to_doc(&tree))
        .map_err(|e| MarkdownInError::Invalid(e.to_string()))?;
    let read = unkept::normal(doc);
    match unkept::unrevived(&read).or_else(|| unkept::first(&read, &unkept::normal(kept))) {
        Some((at, what)) => Err(MarkdownInError::Unkept { at, what }),
        None => Ok(tree),
    }
}

/// Write a block tree as Markdown. Never fails: what the Markdown can't carry is
/// listed in [`MarkdownOut::omits`].
pub fn block_tree_to_markdown(tree: &BlockTree) -> MarkdownOut {
    let repeats = budget::tree_repeats(tree);
    if repeats > MAX_REPEATED_BYTES {
        return MarkdownOut {
            markdown: String::new(),
            complete: false,
            omits: vec![format!(
                "the whole body: its links repeat their targets too often to write as \
                 Markdown ({repeats} bytes of copies, the most is {MAX_REPEATED_BYTES}; every \
                 line inside a link keeps a copy of its target); edit it through the block JSON"
            )],
        };
    }
    let schema = Schema::starter_kit();
    let node = match schema.node_from_doc(&block_tree_to_doc(tree)) {
        Ok(node) => node,
        // The bridge builds schema-valid documents; this would be its bug.
        Err(e) => {
            return MarkdownOut {
                markdown: String::new(),
                complete: false,
                omits: vec![format!(
                    "the content has no Markdown form ({e}); edit it through the block JSON"
                )],
            };
        }
    };
    let markdown = doc_to_markdown(&node);
    let omits = match doc_from_markdown_strict(&schema, &markdown) {
        Ok(read) => match read.to_doc() {
            Ok(doc) => losses::between(tree, &doc_to_block_tree(&doc)),
            Err(e) => vec![format!(
                "the Markdown does not read back ({e}); edit through the block JSON"
            )],
        },
        Err(e) => vec![format!(
            "the Markdown does not read back ({e}); edit through the block JSON"
        )],
    };
    MarkdownOut {
        markdown,
        complete: omits.is_empty(),
        omits,
    }
}

/// `doc` as the editor holds it: validated, and in the form rinch gives it back.
/// rinch adds and drops no attribute on the way (one set to its default stays set),
/// so the bridge writes no attribute the Markdown reader would leave unset.
fn canonical(schema: &Schema, doc: &DocNode) -> Result<DocNode, rinch_editor_core::EditorError> {
    schema.node_from_doc(doc)?.to_doc()
}
