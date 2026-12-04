//! Content in and out of MCP: Markdown for agents, with Ferropress's block-tree JSON
//! alongside for what Markdown can't express. The conversion is
//! [`ferropress_markdown`]; the stored form is always the block tree, exactly as the
//! admin editor writes it.

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};

use ferropress_core::block::BlockTree;

use crate::admin::AdminError;

/// A body to write, as Markdown or as block-tree JSON (not both). Flattened into a
/// tool's arguments.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub(super) struct ContentInput {
    /// The body as Markdown (CommonMark plus ~~strikethrough~~). Headings, paragraphs,
    /// emphasis, links, inline and fenced code, quotes, nested lists, and images that
    /// are uploaded Media (`![alt](/media/<uuid>)`, alone in their paragraph).
    /// Anything Markdown can't map (tables, HTML, footnotes) is refused with the line.
    #[serde(default)]
    pub markdown: Option<String>,
    /// The body as Ferropress block-tree JSON (`{"schema_version":1,"blocks":[…]}`),
    /// for content Markdown can't say (embeds, plugin blocks). Read one back from any
    /// get_* tool to see the shape.
    #[serde(default)]
    pub block_tree: Option<Value>,
}

impl ContentInput {
    /// The body as block-tree JSON, or `None` when neither form was given. Both given
    /// is refused; so is Markdown that doesn't parse (the message names the line).
    pub(super) fn into_tree_json(self) -> Result<Option<Value>, AdminError> {
        match (self.markdown, self.block_tree) {
            (Some(_), Some(_)) => Err(AdminError::BadRequest(
                "give the body as markdown OR block_tree, not both".to_owned(),
            )
            .on_field("markdown")),
            (Some(md), None) => {
                let tree = ferropress_markdown::markdown_to_tree(&md)
                    .map_err(|e| AdminError::BadRequest(e.to_string()).on_field("markdown"))?;
                let value = tree.to_json_value().map_err(AdminError::Internal)?;
                Ok(Some(value))
            }
            (None, tree) => Ok(tree),
        }
    }
}

/// The body of a read, in both forms: `{ "markdown", "markdown_complete",
/// "markdown_omits": […], "block_tree" }`. `markdown_complete` is false when the
/// Markdown left something out; `markdown_omits` says what and where, so an agent
/// knows to edit through `block_tree` instead.
pub(super) fn body_out(block_tree: Value) -> Value {
    match BlockTree::from_json_value(block_tree.clone()) {
        Ok(tree) => {
            let rendered = ferropress_markdown::tree_to_markdown(&tree);
            json!({
                "markdown": rendered.markdown,
                "markdown_complete": rendered.lossless,
                "markdown_omits": rendered.dropped,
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
