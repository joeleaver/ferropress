//! Content in and out of MCP: Markdown for agents, with Ferropress's block-tree JSON
//! alongside for what Markdown can't express. The conversion is
//! [`ferropress_editor_bridge::markdown`]: the block tree goes through the same seam
//! as the admin editor (block tree ⇄ editor document) and rinch-editor-core's
//! Markdown I/O, so there is one dialect for the editor and for agents. The stored
//! form is always the block tree, exactly as the admin editor writes it.

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};

use ferropress_core::block::BlockTree;

use crate::admin::AdminError;

/// A body to write, as Markdown or as block-tree JSON (not both). Flattened into a
/// tool's arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub(super) struct ContentInput {
    /// The body as Markdown: CommonMark plus ~~strikethrough~~, `<u>underline</u>`,
    /// and `\` at the end of a line for a line break. Headings, paragraphs, emphasis,
    /// links, inline and fenced code, one-paragraph quotes, nested lists, separators
    /// (`---`), images that are uploaded Media (`![alt](/media/<uuid>)`, alone in their
    /// paragraph), and embeds and plugin blocks as fenced JSON (```` ```fp:embed ````
    /// holding `{"provider", "url"}`, ```` ```fp:custom ```` holding
    /// `{"plugin", "name", "data"}`), and the read-more break (where a listing stops
    /// showing the post) as a ```` ```fp:more ```` fence holding its link text, or
    /// nothing for the theme's words, between two top-level blocks, once. An image's caption, alignment, link, width and enlarge on click,
    /// a paragraph's or heading's alignment and font size, galleries, layouts (blocks side
    /// by side in cells), spacers, buttons and links that open a new window are written
    /// through `block_tree`. What a post can't hold is refused, never dropped: HTML, footnotes and unsafe links with their line; tables, task
    /// lists, and other formatting with the block they are in.
    #[serde(default)]
    pub markdown: Option<String>,
    /// The body as Ferropress block-tree JSON (`{"schema_version":1,"blocks":[…]}`),
    /// for what Markdown can't say exactly (a read's `markdown_omits` names it). Read
    /// one back from any get_* tool to see the shape. An image takes `"enlarge":true` to open
    /// full size in an overlay when clicked (then no `href`); a gallery takes it for all its
    /// unlinked images (`{"type":"gallery","columns","enlarge"}`). A layout is
    /// `{"type":"layout","gap","row_gap","justify","align","wrap","stack","width"}`
    /// (`width`: wide or full, past the text column) whose children are 1 to 12
    /// `{"type":"cell","size","size_medium","size_narrow","align"}` blocks, each holding any
    /// blocks; a spacer is `{"type":"spacer","height":"3rem"}`; a button is
    /// `{"type":"button","label","href","align","new_window"}` (`align`: left, center or
    /// right; buttons side by side are a layout of cells, one button each); the read-more
    /// break is `{"type":"more","text"}` (`text`: optional link text, plain, one line, at
    /// most 120 characters), at the top level, once; a paragraph or
    /// heading takes `"align"`: left, center, right or justify, and `"font_size"`: a name
    /// `list_font_sizes` lists; a run with an `"href"`
    /// takes `"new_window":true` to open the link in a new window, and any run takes
    /// `"color"`: a theme colour's name `list_colors` lists, or an exact `#rrggbb` (in
    /// Markdown, `<span style="color:NAME">` or `<span style="color:#rrggbb">`). Sizes
    /// are a number and a unit (`2fr`, `33.33%`, `240px`, `auto`), never free CSS.
    #[serde(default)]
    pub block_tree: Option<Value>,
}

/// The largest body a tool accepts, as Markdown and as block-tree JSON: axum's default 2 MiB
/// request limit, which is what the admin editor's save is held to. The MCP request
/// limit is far larger (it carries base64 media), so without this an agent could
/// store a body the admin itself would refuse.
pub(super) const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

impl ContentInput {
    /// The body as block-tree JSON, or `None` when neither form was given. Both given
    /// is refused; so is Markdown that doesn't parse (the message names the line),
    /// and a body over [`MAX_BODY_BYTES`].
    pub(super) fn into_tree_json(self) -> Result<Option<Value>, AdminError> {
        let (tree, field) = match (self.markdown, self.block_tree) {
            (Some(_), Some(_)) => return Err(super::edit::both("markdown", "block_tree")),
            (Some(md), None) => {
                // Bound the parser's input, not only its output: a short tree can come
                // from long Markdown.
                if md.len() > MAX_BODY_BYTES {
                    return Err(AdminError::BadRequest(format!(
                        "the Markdown is {} bytes; the most is {MAX_BODY_BYTES}",
                        md.len()
                    ))
                    .on_field("markdown"));
                }
                let tree = ferropress_editor_bridge::markdown::markdown_to_block_tree(&md)
                    .map_err(|e| AdminError::BadRequest(e.to_string()).on_field("markdown"))?;
                (
                    tree.to_json_value().map_err(AdminError::Internal)?,
                    "markdown",
                )
            }
            (None, Some(tree)) => (tree, "block_tree"),
            (None, None) => return Ok(None),
        };
        let size = serde_json::to_vec(&tree)
            .map_err(|e| AdminError::Internal(e.into()))?
            .len();
        if size > MAX_BODY_BYTES {
            return Err(AdminError::BadRequest(format!(
                "the body is {size} bytes as block-tree JSON; the most is {MAX_BODY_BYTES}"
            ))
            .on_field(field));
        }
        Ok(Some(tree))
    }
}

/// The body of a read, in both forms: `{ "markdown", "markdown_complete",
/// "markdown_omits": […], "block_tree" }`. `markdown_complete` is false when the
/// Markdown left something out; `markdown_omits` says what and where, so an agent
/// knows to edit through `block_tree` instead.
pub(super) fn body_out(block_tree: Value) -> Value {
    match BlockTree::from_json_value(block_tree.clone()) {
        Ok(tree) => {
            let rendered = ferropress_editor_bridge::markdown::block_tree_to_markdown(&tree);
            json!({
                "markdown": rendered.markdown,
                "markdown_complete": rendered.complete,
                "markdown_omits": rendered.omits,
                "block_tree": block_tree,
            })
        }
        // A stored tree that doesn't parse (it shouldn't exist): give it back raw.
        Err(e) => json!({
            "markdown": null,
            "markdown_complete": false,
            "markdown_omits": [format!("the stored block tree doesn't parse: {e}")],
            "block_tree": block_tree,
        }),
    }
}

/// `detail` (a serialized post or page) with its `block_tree` replaced by
/// `content` ([`body_out`]).
pub(super) fn with_body(mut detail: Value) -> Value {
    if let Some(obj) = detail.as_object_mut() {
        let tree = obj.remove("block_tree").unwrap_or(Value::Null);
        obj.insert("content".to_owned(), body_out(tree));
    }
    detail
}
