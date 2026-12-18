//! # ferropress-editor-bridge
//!
//! The **BlockTree ⇄ rinch `DocNode`** converter — the seam between Ferropress's
//! persisted content model ([`ferropress_core::block::BlockTree`]) and the rinch
//! rich-text editor's durable wire shape ([`rinch_editor_core::serialize::DocNode`]).
//!
//! The admin SPA loads a post's `BlockTree` JSON, converts it to a `DocNode`, and
//! hands that to [`Schema::node_from_doc`] to get an editor [`Node`] it can
//! `load_doc`. On save it reads the editor `Node`, serializes it with `to_doc`, and
//! converts the `DocNode` back to a `BlockTree` to `PUT`. This crate owns both
//! directions so the correctness-critical mapping is one host-testable unit.
//!
//! ## The impedance the mapping bridges
//!
//! Ferropress's [`BlockKind`] is a *flat* prose model (paragraph / heading / quote
//! carry inline runs directly; a list's children ARE its items). rinch's editor is
//! a ProseMirror-style *nested* tree whose node/mark **type names must match
//! `Schema::starter_kit()`** or `node_from_doc` hard-errors. The mapping is:
//!
//! | Ferropress `BlockKind` | editor node(s) |
//! |------------------------|----------------|
//! | `Paragraph { runs }`   | `paragraph > (text | hard_break …)` (a `\n` in a run is a `hard_break`) |
//! | `Heading { level, runs }` | `heading{level} > (text …)` |
//! | `Quote { runs }`       | `blockquote > paragraph > (text …)` (blockquote holds *block* content) |
//! | `List { ordered }` + children | `bullet_list`/`ordered_list` > `list_item` > ‹child block›; a nested `List` goes into the item before it (after its one block), else an item of its own |
//! | `Code { language, source }` | `code_block{language} > text` (no `language` attribute when there is none) |
//! | `Image { media, alt, … }` / `Gallery` + image children | in the admin editor, an `embed` atom the admin draws as a figure card, its block held in a [`Figures`] store (see [`figures`]); on the Markdown path, `paragraph > image{src,alt,width}` per image (image is an *inline* atom) |
//! | `Separator`            | `horizontal_rule` |
//! | `More` (the read-more break) | in the admin editor, a figure `embed` (the break's card edits its link text); on the Markdown path, a `code_block` in the `fp:more` language holding its link text |
//! | `Layout` + cell children / `Spacer` | in the admin editor, a figure `embed` like an image's (the layout card edits each cell's blocks in an editor of its own); on the Markdown path, a layout is its cells' blocks one after another and a spacer nothing |
//! | `Button`               | in the admin editor, a figure `embed` (the button card edits its label, link, alignment and new-window flag); on the Markdown path, `paragraph > text` with a `link` mark (its alignment and new-window flag are left out) |
//! | `Embed` / `Custom`     | a `code_block` with a reserved `language` sentinel (see below) |
//!
//! Marks are limited to the set BOTH the editor AND the public renderer
//! ([`ferropress_render` `render_runs`](ferropress-render)) understand — **bold,
//! italic, underline, strike, code** + **link** (via `href`, and `new_window` as the
//! mark's `target`). Marks the editor has
//! but the renderer drops (subscript / superscript / highlight / text_color) are
//! dropped here too, so the in-editor preview and the published page never disagree.
//!
//! ## Documented MVP boundaries (never silent corruption)
//!
//! - **Block uids are regenerated on every save.** The editor's `DocNode` carries no
//!   uid, so a saved tree gets fresh v4 uids. Stable-uid-across-edits matters only
//!   to the (not-yet-wired) revision/diff feature; acceptable for the MVP.
//! - **Embed / Custom** are parked losslessly in a `code_block` whose `language` is a
//!   reserved sentinel and reconstructed exactly on the way back. They *display* as a
//!   code block in the editor (a rough edge), but no author data is lost. (The
//!   starter kit's `embed` node is an atom the app must draw itself with a node view,
//!   keyed by its `data-*` attributes; moving them onto it needs that node view in the
//!   admin first.)
//! - **Inline images mixed with text** — what the toolbar's insert-at-caret produces
//!   inside a non-empty paragraph, heading, or blockquote — are **split out** into their
//!   own top-level `Image` blocks, in document order, so no image is ever dropped. rinch
//!   models an image as an inline atom but a Ferropress `Image` is a block; the split
//!   bridges that (a quote is split *around* the image, since `Quote` can't nest one).
//!   Whitespace-only prose around the image is discarded (it was just spacing). The split
//!   is stable across edits: `block_to_doc` re-wraps each `Image` in its own paragraph,
//!   so a re-load converges rather than churning.
//! - **Editor-only constructs** (tables, task-list checkbox state,
//!   multi-block list items, an ordered list's `start`) and **attributes** (the
//!   `text_align` of a paragraph inside a quote, a paragraph's or heading's `indent`,
//!   an inline image's `title`, a
//!   link's `title`/`target`) have no Ferropress representation. Neither the toolbar
//!   nor the editor's markdown shortcuts ([`MarkdownShortcuts`], which leaves out
//!   rinch's `[ ] `, `==…==` and numbered-list `start`) create them; one that
//!   arrives by pasting HTML degrades (dropped / flattened) rather than corrupting
//!   surrounding prose. A `hard_break` (Shift+Enter) is a `\n` in a run, both ways.
//!
//! ## Markdown (feature `markdown`)
//!
//! [`markdown`] reads and writes a `BlockTree` as Markdown through this same seam and
//! rinch-editor-core's Markdown I/O — the server's MCP endpoint uses it, the admin SPA
//! doesn't enable it. Its input is strict: what the conversion above would drop or
//! reshape is refused, not degraded.

use std::collections::BTreeMap;

use ferropress_core::block::BlockTree;
use rinch_editor_core::serialize::DocNode;
use rinch_editor_core::{Node, Schema};

pub mod button_edit;
#[cfg(test)]
mod button_tests;
pub mod color;
pub mod figure_clipboard;
pub mod figure_edit;
pub mod figure_place;
#[cfg(test)]
mod figure_store_tests;
pub mod figures;
#[cfg(test)]
mod figures_tests;
#[cfg(test)]
mod font_size_tests;
mod from_doc;
mod input_rules;
pub mod layout_edit;
#[cfg(test)]
mod layout_edit_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod link_window_tests;
#[cfg(feature = "markdown")]
pub mod markdown;
pub mod more_edit;
#[cfg(test)]
mod more_tests;
mod plain_text;
pub mod style_edit;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_align_tests;
mod to_doc;

pub use figures::Figures;
use from_doc::blocks_from_node;
pub use input_rules::{MarkdownShortcuts, markdown_shortcuts};
pub use plain_text::plain_text_to_block_tree;
use to_doc::{block_to_doc, branch};

// ── The `src` convention for images + the Embed/Custom sentinels ─────────────────

// An editor `image` node's `src` is the media original's REAL served URL
// (`ferropress_core::media_url` → `/media/{token}`), so the live editor actually
// displays the image — and it is the SAME URL the public page renders (the serve layer
// rewrites `data-media-id` into it), so the in-editor preview never disagrees with the
// published page. On save the token is recovered from that URL
// (`ferropress_core::media_token_from_url`); the persisted `BlockKind::Image` keeps only
// the opaque media token (a uuid), never a URL.

/// Reserved `code_block` `language` values that mark a parked non-prose block.
const SENTINEL_EMBED: &str = "fp:embed";
const SENTINEL_CUSTOM: &str = "fp:custom";
/// Parks a form block (`form_embed`, or a form body's `form_field` / `form_submit`): its
/// payload is the block's kind as JSON (`{"type": "form_embed", "form": "…"}`).
const SENTINEL_FORM: &str = "fp:form";
/// Parks a read-more break on the Markdown path: its payload is the break's link text,
/// as plain text (empty when the theme chooses the words).
const SENTINEL_MORE: &str = "fp:more";

/// The editor's paragraph and heading attribute that holds a block's `align`
/// (rinch's `setTextAlign*` commands set it).
const TEXT_ALIGN_ATTR: &str = "text_align";

/// The editor's paragraph and heading attribute that holds a block's `font_size`: an
/// attribute of the app's own, which rinch keeps through edits (Enter gives both halves
/// it), writes on the block in the canvas, and carries through copy and paste. Turning a
/// paragraph into a heading, or a heading into another level, drops it.
pub const FONT_SIZE_ATTR: &str = "data-fp-size";

// ── Public API ───────────────────────────────────────────────────────────────────

/// The error from the two convenience helpers ([`block_tree_json_to_node`] /
/// [`node_to_block_tree_json`]). The pure converters ([`block_tree_to_doc`] /
/// [`doc_to_block_tree`]) are total and never fail.
#[derive(Debug, Clone)]
pub enum BridgeError {
    /// The stored `BlockTree` JSON did not parse / version-check, or re-serializing
    /// the converted tree failed.
    BlockTree(String),
    /// The editor rejected the converted document (schema validation), or serializing
    /// the editor `Node` failed.
    Editor(String),
    /// This many figure atoms in the document name a block the [`Figures`] store
    /// doesn't hold (see [`figures::missing_figures`]); saving would drop them.
    MissingFigures(usize),
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BridgeError::BlockTree(m) => write!(f, "block tree: {m}"),
            BridgeError::Editor(m) => write!(f, "editor: {m}"),
            BridgeError::MissingFigures(n) => {
                let (count, them) = if *n == 1 {
                    ("a picture".to_owned(), "it")
                } else {
                    (format!("{n} pictures"), "them")
                };
                write!(
                    f,
                    "{count} in the document came from another tab or window without \
                     {} details, so saving would lose {them}. Remove {them} and insert \
                     {them} again from the media library",
                    if *n == 1 { "its" } else { "their" }
                )
            }
        }
    }
}

impl std::error::Error for BridgeError {}

/// Convert a persisted `BlockTree` (its `serde_json::Value` form, as the admin API
/// serves it) into a validated editor [`Node`] ready for `EditorHandle::load_doc`.
/// Its figures (images, galleries) go into `figures`, which the admin keeps for
/// [`node_to_block_tree_json`] (see [`figures`]).
pub fn block_tree_json_to_node(
    schema: &Schema,
    value: &serde_json::Value,
    figures: &mut Figures,
) -> Result<Node, BridgeError> {
    let tree = BlockTree::from_json_value(value.clone())
        .map_err(|e| BridgeError::BlockTree(e.to_string()))?;
    let doc = block_tree_to_editor_doc(&tree, figures);
    schema
        .node_from_doc(&doc)
        .map_err(|e| BridgeError::Editor(e.to_string()))
}

/// Convert an editor [`Node`] (from `EditorHandle::doc()`) into a persisted
/// `BlockTree` (its `serde_json::Value` form, to `PUT` back to the admin API),
/// reading its figures from `figures`.
pub fn node_to_block_tree_json(
    node: &Node,
    figures: &Figures,
) -> Result<serde_json::Value, BridgeError> {
    let doc = node
        .to_doc()
        .map_err(|e| BridgeError::Editor(e.to_string()))?;
    let tree = editor_doc_to_block_tree(&doc, figures)?;
    tree.to_json_value()
        .map_err(|e| BridgeError::BlockTree(e.to_string()))
}

/// Convert a [`BlockTree`] into a root `doc` [`DocNode`], images as inline atoms (the
/// Markdown path: see [`to_doc::block_to_doc`]). Total — always produces a
/// schema-valid document (an empty tree becomes a single empty paragraph, since the
/// `doc` node's content is `block+`).
pub fn block_tree_to_doc(tree: &BlockTree) -> DocNode {
    doc_of(tree, None)
}

/// Convert a [`BlockTree`] into the admin editor's root `doc` [`DocNode`]: as
/// [`block_tree_to_doc`], but each image and gallery is a figure `embed` whose block
/// `figures` holds.
pub fn block_tree_to_editor_doc(tree: &BlockTree, figures: &mut Figures) -> DocNode {
    doc_of(tree, Some(figures))
}

fn doc_of(tree: &BlockTree, mut figures: Option<&mut Figures>) -> DocNode {
    let mut content: Vec<DocNode> = tree
        .blocks
        .iter()
        .flat_map(|b| block_to_doc(b, figures.as_deref_mut()))
        .collect();
    if content.is_empty() {
        content.push(branch("paragraph", BTreeMap::new(), Vec::new()));
    }
    branch("doc", BTreeMap::new(), content)
}

/// Convert a root `doc` [`DocNode`] back into a [`BlockTree`] (the Markdown path: a
/// figure `embed` has no block here and is dropped).
/// Total — unmappable nodes are dropped rather than corrupting their neighbours.
/// Fresh v4 uids are minted for every block (the wire shape carries none).
pub fn doc_to_block_tree(doc: &DocNode) -> BlockTree {
    let blocks = doc
        .content
        .iter()
        .flat_map(|n| blocks_from_node(n, None))
        .collect();
    BlockTree::from_blocks(blocks)
}

/// Convert the admin editor's root `doc` [`DocNode`] back into a [`BlockTree`],
/// reading each figure `embed`'s block from `figures`. Refused
/// ([`BridgeError::MissingFigures`]) when a figure atom names a block `figures`
/// doesn't hold, rather than dropping that figure.
pub fn editor_doc_to_block_tree(
    doc: &DocNode,
    figures: &Figures,
) -> Result<BlockTree, BridgeError> {
    let missing = figures::missing_figures(doc, figures);
    if missing > 0 {
        return Err(BridgeError::MissingFigures(missing));
    }
    let mut doc = doc.clone();
    color::editor_marks_to_runs(&mut doc);
    let blocks = doc
        .content
        .iter()
        .flat_map(|n| blocks_from_node(n, Some(figures)))
        .collect();
    Ok(BlockTree::from_blocks(blocks))
}
