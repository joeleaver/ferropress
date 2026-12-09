//! Figures on the clipboard, so one pasted into another tab (another
//! [`Figures`] store) keeps its block.
//!
//! The html rinch copies names each figure only by its key
//! ([`FIGURE_REF_ATTR`](crate::figures::FIGURE_REF_ATTR)). On copy the admin
//! adds the copied figures' blocks under [`FIGURES_MIME`]
//! ([`Figures::clipboard_payload`]). On paste it reads the keys of the pasted
//! html ([`figure_keys_in_html`]) and, for those its own store doesn't hold,
//! takes the blocks from that payload ([`Figures::pasted_figures`]), checks
//! their media, and [adopts](Figures::adopt) them before the paste lands. A key
//! with no valid block beside it is refused ([`PasteRefusal`]); the paste is
//! then not made at all, so no figure is quietly lost.

use std::collections::BTreeMap;

use ferropress_core::block::{Block, BlockKind, BlockTree};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::html::slice_from_pasted_html;

use crate::figures::{Figures, figure_keys, figure_kind};

/// The clipboard type the copied figures' blocks travel under: a JSON object
/// of blocks by key (see the module docs).
pub const FIGURES_MIME: &str = "application/x-ferropress-figures";

/// Why a paste naming figures this store doesn't hold can't be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteRefusal {
    /// The clipboard has no block for a pasted figure (copied by an older admin,
    /// or by a browser that doesn't carry custom clipboard types across).
    NotCarried,
    /// The clipboard's block for a pasted figure isn't a valid figure.
    Invalid(String),
}

impl std::fmt::Display for PasteRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PasteRefusal::NotCarried => f.write_str(
                "a picture in it was copied without its details (from another window \
                 or browser), so nothing was pasted. Insert the picture from the media \
                 library instead",
            ),
            PasteRefusal::Invalid(why) => write!(
                f,
                "a picture in it isn't one this editor can keep ({why}), so nothing was \
                 pasted"
            ),
        }
    }
}

/// The figure keys a pasted `html` names, read the way the paste itself will
/// read it (rinch's paste parser over `schema`). Empty when it names none or
/// doesn't parse.
pub fn figure_keys_in_html(schema: &Schema, html: &str) -> Vec<String> {
    slice_from_pasted_html(schema, html)
        .map(|slice| figure_keys(&slice.content))
        .unwrap_or_default()
}

/// The media tokens `block` (an image, or a gallery of them) shows.
pub fn media_of(block: &Block) -> Vec<String> {
    let mut media = Vec::new();
    if let BlockKind::Image { media: token, .. } = &block.kind {
        media.push(token.clone());
    }
    for child in &block.children {
        media.extend(media_of(child));
    }
    media
}

impl Figures {
    /// The [`FIGURES_MIME`] payload for a copy of the figures under `keys`: the
    /// blocks this store holds for them, by key. `None` when it holds none of them.
    pub fn clipboard_payload(&self, keys: &[String]) -> Option<String> {
        let blocks: BTreeMap<&str, &Block> = keys
            .iter()
            .filter_map(|key| Some((key.as_str(), self.get(key)?)))
            .collect();
        if blocks.is_empty() {
            return None;
        }
        serde_json::to_string(&blocks).ok()
    }

    /// The figures a paste naming `keys` brings that this store doesn't hold yet,
    /// read from the clipboard's [`FIGURES_MIME`] `payload`, each to
    /// [`adopt`](Figures::adopt) under its key once its media is checked. Empty
    /// when every key is held (a paste within this tab). Refused when one isn't
    /// held and the payload has no valid figure for it.
    pub fn pasted_figures(
        &self,
        keys: &[String],
        payload: Option<&str>,
    ) -> Result<Vec<(String, Block)>, PasteRefusal> {
        let unknown: Vec<&String> = keys.iter().filter(|key| !self.holds(key)).collect();
        if unknown.is_empty() {
            return Ok(Vec::new());
        }
        let mut carried: BTreeMap<String, Block> = payload
            .and_then(|p| serde_json::from_str(p).ok())
            .unwrap_or_default();
        unknown
            .into_iter()
            .map(|key| {
                let block = carried.remove(key).ok_or(PasteRefusal::NotCarried)?;
                valid_figure(&block)?;
                Ok((key.clone(), block))
            })
            .collect()
    }
}

/// `block` is a figure that would pass a save's validation.
fn valid_figure(block: &Block) -> Result<(), PasteRefusal> {
    if figure_kind(&block.kind).is_none() {
        return Err(PasteRefusal::Invalid(format!(
            "it is a {} block",
            block.kind.type_name()
        )));
    }
    BlockTree::from_blocks(vec![block.clone()])
        .validate()
        .map_err(|e| PasteRefusal::Invalid(e.to_string()))
}
