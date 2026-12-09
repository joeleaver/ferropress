//! What a block tree must satisfy to be WRITTEN: the rules serde can't say.
//!
//! Parsing ([`BlockTree::from_json_value`]) accepts any tree of the right shape, so
//! a stored tree always renders (the renderer is defensive about every value).
//! A save — from the admin editor, the admin API or MCP — additionally runs
//! [`BlockTree::validate`], which refuses a value the renderer would otherwise
//! have to quietly drop: an image alignment it doesn't know, an unsafe image link,
//! a gallery holding something other than images, an image holding children
//! (hidden on the page, yet indexed by search), an empty gallery. Each block's
//! `uid` is its identity, so two blocks sharing one is refused too (the editor
//! tells a gallery's images apart by it). The error names the block by its path
//! (`blocks[2].children[0]`) so an author or agent can find it.

use std::collections::HashMap;

use super::{
    Block, BlockKind, BlockTree, GALLERY_COLUMNS_RANGE, IMAGE_ALIGNMENTS, IMAGE_WIDTH_RANGE,
};
use crate::error::{CoreError, Result};

impl BlockTree {
    /// Check the rules a tree must meet to be saved (see the module docs):
    ///
    /// - an `image`'s `align` is one of [`IMAGE_ALIGNMENTS`], its `href` is
    ///   non-empty and passes [`crate::is_safe_href`], its `width` is within
    ///   [`IMAGE_WIDTH_RANGE`], and it has no children;
    /// - a `gallery` holds at least one block, all of them `image`s, and its
    ///   `columns` is within [`GALLERY_COLUMNS_RANGE`];
    /// - a `separator` has no children;
    /// - no two blocks anywhere in the tree share a `uid`.
    pub fn validate(&self) -> Result<()> {
        for (i, block) in self.blocks.iter().enumerate() {
            block.validate(&format!("blocks[{i}]"))?;
        }
        let mut seen = HashMap::new();
        for (i, block) in self.blocks.iter().enumerate() {
            block.unique_uids(&format!("blocks[{i}]"), &mut seen)?;
        }
        Ok(())
    }
}

fn invalid(path: &str, what: &str, detail: String) -> CoreError {
    CoreError::Validation(format!("{path} ({what}): {detail}"))
}

impl Block {
    fn validate(&self, path: &str) -> Result<()> {
        match &self.kind {
            BlockKind::Image {
                align, href, width, ..
            } => {
                if let Some(align) = align
                    && !IMAGE_ALIGNMENTS.contains(&align.as_str())
                {
                    return Err(invalid(
                        path,
                        "image",
                        format!(
                            "align {align:?} is not one of {}",
                            IMAGE_ALIGNMENTS.join(", ")
                        ),
                    ));
                }
                if let Some(href) = href
                    && (href.is_empty() || !crate::is_safe_href(href))
                {
                    return Err(invalid(
                        path,
                        "image",
                        format!("href {href:?} is not a safe link"),
                    ));
                }
                if !self.children.is_empty() {
                    return Err(invalid(
                        path,
                        "image",
                        "an image holds no children".to_owned(),
                    ));
                }
                if let Some(width) = width
                    && !IMAGE_WIDTH_RANGE.contains(width)
                {
                    return Err(invalid(
                        path,
                        "image",
                        format!(
                            "width {width} is outside {}..={} px",
                            IMAGE_WIDTH_RANGE.start(),
                            IMAGE_WIDTH_RANGE.end()
                        ),
                    ));
                }
            }
            BlockKind::Gallery { columns } => {
                if let Some(columns) = columns
                    && !GALLERY_COLUMNS_RANGE.contains(columns)
                {
                    return Err(invalid(
                        path,
                        "gallery",
                        format!(
                            "columns {columns} is outside {}..={}",
                            GALLERY_COLUMNS_RANGE.start(),
                            GALLERY_COLUMNS_RANGE.end()
                        ),
                    ));
                }
                if self.children.is_empty() {
                    return Err(invalid(
                        path,
                        "gallery",
                        "a gallery holds at least one image".to_owned(),
                    ));
                }
                if let Some((i, other)) = self
                    .children
                    .iter()
                    .enumerate()
                    .find(|(_, c)| !matches!(c.kind, BlockKind::Image { .. }))
                {
                    return Err(invalid(
                        path,
                        "gallery",
                        format!(
                            "children[{i}] is a {} block; a gallery holds only images",
                            other.kind.type_name()
                        ),
                    ));
                }
            }
            BlockKind::Separator {} => {
                if !self.children.is_empty() {
                    return Err(invalid(
                        path,
                        "separator",
                        "a separator holds no children".to_owned(),
                    ));
                }
            }
            BlockKind::Paragraph { .. }
            | BlockKind::Heading { .. }
            | BlockKind::Quote { .. }
            | BlockKind::List { .. }
            | BlockKind::Code { .. }
            | BlockKind::Embed { .. }
            | BlockKind::Custom { .. } => {}
        }
        for (i, child) in self.children.iter().enumerate() {
            child.validate(&format!("{path}.children[{i}]"))?;
        }
        Ok(())
    }

    /// Refuse a `uid` that a block met earlier in the walk (`seen`: uid → its path)
    /// already has.
    fn unique_uids<'a>(&'a self, path: &str, seen: &mut HashMap<&'a str, String>) -> Result<()> {
        if let Some(first) = seen.insert(self.uid.as_str(), path.to_owned()) {
            return Err(invalid(
                path,
                self.kind.type_name(),
                format!(
                    "uid {:?} is already {first}'s; each block needs its own",
                    self.uid
                ),
            ));
        }
        for (i, child) in self.children.iter().enumerate() {
            child.unique_uids(&format!("{path}.children[{i}]"), seen)?;
        }
        Ok(())
    }
}

impl BlockKind {
    /// A plain image: `media` with its `alt` text, and no caption, alignment, link or
    /// width.
    pub fn image(media: impl Into<String>, alt: impl Into<String>) -> BlockKind {
        BlockKind::Image {
            media: media.into(),
            alt: alt.into(),
            caption: Vec::new(),
            align: None,
            href: None,
            width: None,
        }
    }

    /// The kind's `type` tag on the wire (`"paragraph"`, `"image"`, …).
    pub fn type_name(&self) -> &'static str {
        match self {
            BlockKind::Paragraph { .. } => "paragraph",
            BlockKind::Heading { .. } => "heading",
            BlockKind::Image { .. } => "image",
            BlockKind::Gallery { .. } => "gallery",
            BlockKind::Separator {} => "separator",
            BlockKind::Quote { .. } => "quote",
            BlockKind::List { .. } => "list",
            BlockKind::Code { .. } => "code",
            BlockKind::Embed { .. } => "embed",
            BlockKind::Custom { .. } => "custom",
        }
    }
}
