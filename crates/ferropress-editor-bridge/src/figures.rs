//! Figures — image and gallery blocks — in the admin editor.
//!
//! An `Image` block carries a caption (inline runs), an alignment, a link and a
//! width; a `Gallery` holds a list of such images. rinch's inline `image` atom has
//! room for none of that, so in the editor each figure is the starter kit's
//! `embed` block atom, which the admin draws with its own node view (the figure
//! card). The atom carries two app `data-*` attributes:
//!
//! - [`FIGURE_KIND_ATTR`]: `image` or `gallery`, so the node view can match it;
//! - [`FIGURE_REF_ATTR`]: a key into a [`Figures`] store that holds the block itself.
//!
//! **Why a store and not the attributes themselves.** rinch bounds an app data
//! attribute's value at 1 KiB (`MAX_DATA_ATTR_VALUE`) and drops a longer one; a
//! long caption, or a gallery of a dozen captioned images, would not fit, and
//! splitting JSON across attributes would only move the limit. The store has no
//! such bound.
//!
//! **Why that is safe through edits.** An entry is never changed: editing a figure
//! [`hold`](Figures::hold)s the edited block under a NEW key and points the atom at
//! it (one attribute step). Undo puts the old key back, and the old entry is still
//! there, so undo, redo, copy and paste within the editor all keep the figure
//! exactly. Keys are random (v4 uuids), so a key from another session that happens
//! to reach this editor can never name a different figure: an unknown key reads
//! back as no block at all (the one loss, documented: a figure pasted in from
//! another browser tab).

use std::collections::{BTreeMap, HashMap};

use ferropress_core::block::{Block, BlockKind};
use rinch_editor_core::serialize::{DocNode, JsonAttr};
use uuid::Uuid;

/// The `embed` attribute naming which figure the atom is: [`FIGURE_KIND_IMAGE`] or
/// [`FIGURE_KIND_GALLERY`].
pub const FIGURE_KIND_ATTR: &str = "data-fp-kind";
/// The `embed` attribute holding the figure's key in its [`Figures`] store.
pub const FIGURE_REF_ATTR: &str = "data-fp-figure";
/// [`FIGURE_KIND_ATTR`]'s value for an `Image` block.
pub const FIGURE_KIND_IMAGE: &str = "image";
/// [`FIGURE_KIND_ATTR`]'s value for a `Gallery` block.
pub const FIGURE_KIND_GALLERY: &str = "gallery";

/// The figure blocks an editor document points at, by key (see the module docs).
/// Entries are immutable; one store lives as long as the admin app, shared by every
/// document it opens.
#[derive(Debug, Default, Clone)]
pub struct Figures {
    held: HashMap<String, Block>,
}

impl Figures {
    pub fn new() -> Figures {
        Figures::default()
    }

    /// Hold `block` (an `Image` or a `Gallery`, with its children) under a fresh
    /// key, and return the key. `None` for any other kind of block.
    pub fn hold(&mut self, block: Block) -> Option<String> {
        figure_kind(&block.kind)?;
        let key = Uuid::new_v4().to_string();
        self.held.insert(key.clone(), block);
        Some(key)
    }

    /// The block held under `key`.
    pub fn get(&self, key: &str) -> Option<&Block> {
        self.held.get(key)
    }

    /// How many blocks it holds.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// `block` as the `embed` atom that stands for it in the editor, holding it under
    /// a fresh key. `None` for a block that isn't a figure.
    pub(crate) fn embed_for(&mut self, block: &Block) -> Option<DocNode> {
        let kind = figure_kind(&block.kind)?;
        let key = self.hold(block.clone())?;
        Some(DocNode {
            node_type: "embed".to_owned(),
            attrs: figure_attrs(kind, &key),
            content: Vec::new(),
            text: None,
            marks: Vec::new(),
        })
    }

    /// The block an `embed` atom stands for, with fresh uids (the same figure pasted
    /// twice must not save two blocks with one uid). `None` for an embed that isn't
    /// one of ours, or whose key this store doesn't hold.
    pub(crate) fn block_for(&self, node: &DocNode) -> Option<Block> {
        let JsonAttr::Str(key) = node.attrs.get(FIGURE_REF_ATTR)? else {
            return None;
        };
        let mut block = self.get(key)?.clone();
        fresh_uids(&mut block);
        Some(block)
    }
}

/// The figure kind (`FIGURE_KIND_*`) of a block kind, or `None` when it isn't one.
pub fn figure_kind(kind: &BlockKind) -> Option<&'static str> {
    match kind {
        BlockKind::Image { .. } => Some(FIGURE_KIND_IMAGE),
        BlockKind::Gallery { .. } => Some(FIGURE_KIND_GALLERY),
        _ => None,
    }
}

/// The attributes of a figure's `embed` atom, as a `DocNode` carries them.
pub fn figure_attrs(kind: &str, key: &str) -> BTreeMap<String, JsonAttr> {
    let mut attrs = BTreeMap::new();
    attrs.insert(FIGURE_KIND_ATTR.to_owned(), JsonAttr::Str(kind.to_owned()));
    attrs.insert(FIGURE_REF_ATTR.to_owned(), JsonAttr::Str(key.to_owned()));
    attrs
}

fn fresh_uids(block: &mut Block) {
    block.uid = Uuid::new_v4().to_string();
    for child in &mut block.children {
        fresh_uids(child);
    }
}
