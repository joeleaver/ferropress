//! Figures — image, gallery, layout, spacer and form blocks — in the admin editor.
//!
//! An `Image` block carries a caption (inline runs), an alignment, a link and a
//! width; a `Gallery` holds a list of such images; a `Layout` holds cells of any
//! blocks; a `Spacer` is a height. A post's `FormEmbed` names a form; a form body's
//! `FormField` and `FormSubmit` are its fields and its button, each with settings
//! no editor node has room for. rinch's document has room for none of that (its
//! inline `image` atom has no caption, and its node views draw only leaf nodes, so
//! a layout's cells can't be editable regions of the one document), so in the
//! editor each figure is the starter kit's `embed` block atom, which the admin draws
//! with its own node view (the figure card; a layout's card edits each cell's
//! blocks in an editor of their own). The atom carries two app `data-*` attributes:
//!
//! - [`FIGURE_KIND_ATTR`]: `image`, `gallery`, `layout`, `spacer`, `form_embed`,
//!   `form_field` or `form_submit`, so the node view can match it;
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
//! to reach this editor can never name a different figure.
//!
//! **What is kept, and for how long.** An entry is needed while the document or
//! its undo history can point at it. [`Figures::collect`] keeps exactly those
//! (the document, and every document undo and redo can bring back: see
//! [`reachable_keys`]) plus whatever was held since the last collection (a new
//! key is held just before the atom points at it), and drops the rest. The admin
//! collects when it loads a document (a load starts a new history) and whenever
//! the store has doubled since the last collection
//! ([`wants_collect`](Figures::wants_collect)), so the store stays proportional to
//! what the editor can still show.
//!
//! **Copy and paste between tabs.** Another tab's store is not this one, so a
//! figure pasted from it names a key this store doesn't hold. The admin puts the
//! copied figures' blocks on the clipboard beside the html (see
//! [`crate::figure_clipboard`]) and adopts them under their own keys before the
//! paste lands; a figure it can't adopt is refused at the paste, visibly. A
//! document that still names a key the store lacks is refused at save
//! ([`missing_figures`]), never saved without the figure.

use std::collections::{BTreeMap, HashMap, HashSet};

use ferropress_core::block::{Block, BlockKind};
use rinch_editor_core::serialize::{DocNode, JsonAttr};
use rinch_editor_core::state::EditorState;
use rinch_editor_core::{Fragment, Node};
use uuid::Uuid;

/// The `embed` attribute naming which figure the atom is: [`FIGURE_KIND_IMAGE`],
/// [`FIGURE_KIND_GALLERY`], [`FIGURE_KIND_LAYOUT`] or [`FIGURE_KIND_SPACER`].
pub const FIGURE_KIND_ATTR: &str = "data-fp-kind";
/// The `embed` attribute holding the figure's key in its [`Figures`] store.
pub const FIGURE_REF_ATTR: &str = "data-fp-figure";
/// [`FIGURE_KIND_ATTR`]'s value for an `Image` block.
pub const FIGURE_KIND_IMAGE: &str = "image";
/// [`FIGURE_KIND_ATTR`]'s value for a `Gallery` block.
pub const FIGURE_KIND_GALLERY: &str = "gallery";
/// [`FIGURE_KIND_ATTR`]'s value for a `Layout` block (its cells ride along).
pub const FIGURE_KIND_LAYOUT: &str = "layout";
/// [`FIGURE_KIND_ATTR`]'s value for a `Spacer` block.
pub const FIGURE_KIND_SPACER: &str = "spacer";
/// [`FIGURE_KIND_ATTR`]'s value for a `FormEmbed` block (a form shown in a post).
pub const FIGURE_KIND_FORM_EMBED: &str = "form_embed";
/// [`FIGURE_KIND_ATTR`]'s value for a form body's `FormField` block.
pub const FIGURE_KIND_FORM_FIELD: &str = "form_field";
/// [`FIGURE_KIND_ATTR`]'s value for a form body's `FormSubmit` block.
pub const FIGURE_KIND_FORM_SUBMIT: &str = "form_submit";

/// The store size below which [`Figures::wants_collect`] never asks: collecting a
/// handful of entries saves nothing.
const MIN_COLLECT_AT: usize = 64;

/// The figure blocks an editor document points at, by key (see the module docs).
/// Entries are immutable; one store serves the admin's one editor.
#[derive(Debug, Clone)]
pub struct Figures {
    held: HashMap<String, Block>,
    /// Keys held since the last [`collect`](Figures::collect): kept by the next one
    /// even when nothing points at them yet.
    young: HashSet<String>,
    /// The size at which [`wants_collect`](Figures::wants_collect) asks again.
    collect_at: usize,
}

impl Default for Figures {
    fn default() -> Figures {
        Figures {
            held: HashMap::new(),
            young: HashSet::new(),
            collect_at: MIN_COLLECT_AT,
        }
    }
}

impl Figures {
    pub fn new() -> Figures {
        Figures::default()
    }

    /// Hold `block` (a figure: [`figure_kind`], with its children) under a fresh
    /// key, and return the key. `None` for any other kind of block.
    pub fn hold(&mut self, block: Block) -> Option<String> {
        figure_kind(&block.kind)?;
        let key = Uuid::new_v4().to_string();
        self.young.insert(key.clone());
        self.held.insert(key.clone(), block);
        Some(key)
    }

    /// Hold `block` under `key`, the key another store (another tab) gave it, so a
    /// pasted atom naming that key reads it. A key this store already holds keeps
    /// its block (keys are random, so the same key is the same figure). `false` for
    /// a block that isn't a figure.
    pub fn adopt(&mut self, key: String, block: Block) -> bool {
        if figure_kind(&block.kind).is_none() {
            return false;
        }
        if !self.held.contains_key(&key) {
            self.young.insert(key.clone());
            self.held.insert(key, block);
        }
        true
    }

    /// The block held under `key`.
    pub fn get(&self, key: &str) -> Option<&Block> {
        self.held.get(key)
    }

    /// Whether `key` is held.
    pub fn holds(&self, key: &str) -> bool {
        self.held.contains_key(key)
    }

    /// How many blocks it holds.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Whether the store has grown enough since the last [`collect`](Self::collect)
    /// (to twice what that one kept, and at least [`MIN_COLLECT_AT`]) to be worth
    /// collecting again. Doubling keeps the walk's cost proportional to the holds.
    pub fn wants_collect(&self) -> bool {
        self.held.len() >= self.collect_at
    }

    /// Drop every entry `state` can no longer reach (its document, and every
    /// document its undo history can bring back: [`reachable_keys`]), except those
    /// held since the last collection. Returns how many were dropped.
    pub fn collect(&mut self, state: &EditorState) -> usize {
        let reachable = reachable_keys(state);
        let young = std::mem::take(&mut self.young);
        let before = self.held.len();
        self.held
            .retain(|key, _| reachable.contains(key) || young.contains(key));
        self.collect_at = (self.held.len() * 2).max(MIN_COLLECT_AT);
        before - self.held.len()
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
        BlockKind::Layout { .. } => Some(FIGURE_KIND_LAYOUT),
        BlockKind::Spacer { .. } => Some(FIGURE_KIND_SPACER),
        BlockKind::FormEmbed { .. } => Some(FIGURE_KIND_FORM_EMBED),
        BlockKind::FormField { .. } => Some(FIGURE_KIND_FORM_FIELD),
        BlockKind::FormSubmit { .. } => Some(FIGURE_KIND_FORM_SUBMIT),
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

/// Every figure key the nodes of `fragment` (and their descendants) point at, in
/// document order, each once.
pub fn figure_keys(fragment: &Fragment) -> Vec<String> {
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    collect_keys(fragment, &mut |key| {
        if seen.insert(key.to_owned()) {
            keys.push(key.to_owned());
        }
    });
    keys
}

fn collect_keys(fragment: &Fragment, found: &mut impl FnMut(&str)) {
    for node in fragment.children() {
        if let Some(key) = figure_key(node) {
            found(key);
        }
        collect_keys(node.content(), found);
    }
}

/// The key a figure atom points at; `None` for any other node.
fn figure_key(node: &Node) -> Option<&str> {
    if node.type_name() != "embed" {
        return None;
    }
    node.attrs().get_str(FIGURE_REF_ATTR)
}

/// The figure keys `state` can reach: those its document points at, and those of
/// every document undo and redo can bring back. Found by undoing (then redoing)
/// on copies of the state until the history runs out, so it is exactly what the
/// editor's own Undo and Redo could show again.
pub fn reachable_keys(state: &EditorState) -> HashSet<String> {
    use rinch_editor_core::plugins::history::{redo, undo};

    let mut keys = HashSet::new();
    let mut add = |doc: &Node| {
        collect_keys(doc.content(), &mut |key| {
            keys.insert(key.to_owned());
        });
    };
    add(&state.doc);
    for step in [undo(), redo()] {
        let mut at = state.clone();
        loop {
            let mut next = None;
            if !step(&at, Some(&mut |tr| next = Some(tr))) {
                break;
            }
            let Some(tr) = next else { break };
            at = at.apply(tr);
            add(&at.doc);
        }
    }
    keys
}

/// How many figure atoms in `doc` name a key `figures` doesn't hold (a figure
/// pasted from another tab whose block didn't come with it). A save must refuse
/// such a document rather than save it without them.
pub fn missing_figures(doc: &DocNode, figures: &Figures) -> usize {
    let own = |n: &DocNode| {
        n.node_type == "embed"
            && (n.attrs.contains_key(FIGURE_KIND_ATTR) || n.attrs.contains_key(FIGURE_REF_ATTR))
    };
    let held = |n: &DocNode| match n.attrs.get(FIGURE_REF_ATTR) {
        Some(JsonAttr::Str(key)) => figures.holds(key),
        _ => false,
    };
    let here = usize::from(own(doc) && !held(doc));
    here + doc
        .content
        .iter()
        .map(|child| missing_figures(child, figures))
        .sum::<usize>()
}

fn fresh_uids(block: &mut Block) {
    block.uid = Uuid::new_v4().to_string();
    for child in &mut block.children {
        fresh_uids(child);
    }
}
