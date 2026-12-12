//! The typed JSON block tree — Ferropress's content body representation.
//!
//! ARCHITECTURE INVARIANT: the canonical block tree is stored as a native
//! **`Value::Json`** field in the database (rhypedb gained write-capable `Json`
//! values at rev `2a9bf28`; it was previously a JSON `String` only because
//! rhypedb's `Json` scalar was write-dead at the time — `String` was the only
//! way to round-trip JSON through the store). Storing it as JSON means it flows
//! through the JSON API
//! boundary without double-encoding — the editor reads `"block_tree": {…}`, not
//! an escaped `"{\"blocks\":…}"` string. Every block carries a stable UID so
//! edits/diffs/revisions can address individual blocks across versions, and the
//! tree carries a `schema_version` from commit #1 so the format can evolve with
//! an explicit migration rather than ambiguous best-effort parsing.
//!
//! This model is defined INDEPENDENTLY of rinch's content-editor types
//! (`BlockData`/`InlineRunData`/…). Core has no rinch dependency; the admin SPA
//! serializes rinch's editor state into this shape over the wire. (rinch CE
//! serde is rinch issue #50, in-flight upstream — but core does not wait on it.)

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

mod validate;

/// The values [`BlockKind::Image`]'s `align` may take.
pub const IMAGE_ALIGNMENTS: [&str; 5] = ["left", "right", "center", "wide", "full"];

/// The widths, in CSS pixels, [`BlockKind::Image`]'s `width` may take.
pub const IMAGE_WIDTH_RANGE: RangeInclusive<u32> = 1..=10_000;

/// The column counts [`BlockKind::Gallery`]'s `columns` may take.
pub const GALLERY_COLUMNS_RANGE: RangeInclusive<u8> = 1..=8;

/// Bumped whenever the on-the-wire block JSON shape changes incompatibly. Stored
/// in every `BlockTree` so a reader can refuse / migrate older trees explicitly.
pub const BLOCK_SCHEMA_VERSION: u32 = 1;

/// The opaque, validated wrapper around the canonical block tree as persisted
/// (a native `Value::Json`). Construct via `from_blocks` (stamps the version) or
/// `from_json_value` (validates it parses + version-checks). The renderer
/// (`ferropress-render`) is the only consumer that walks the parsed form.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BlockTree {
    pub schema_version: u32,
    pub blocks: Vec<Block>,
}

impl BlockTree {
    /// Build a tree from blocks, stamping the current schema version.
    pub fn from_blocks(blocks: Vec<Block>) -> Self {
        Self {
            schema_version: BLOCK_SCHEMA_VERSION,
            blocks,
        }
    }

    /// Parse + validate the persisted `Value::Json` form.
    pub fn from_json_value(value: serde_json::Value) -> crate::error::Result<Self> {
        let tree: BlockTree = serde_json::from_value(value)?;
        // TODO: if tree.schema_version > BLOCK_SCHEMA_VERSION -> Validation error;
        // if older, route through a registered block-tree migration.
        Ok(tree)
    }

    /// Serialize to a `serde_json::Value` for storage in a `Value::Json` field.
    pub fn to_json_value(&self) -> crate::error::Result<serde_json::Value> {
        Ok(serde_json::to_value(self)?)
    }

    /// Flatten the tree to its plain reading text — the projection the persisted
    /// `plaintext` field carries for `@vectorize` semantic search. Every editor
    /// save re-derives this so the search index tracks the edited body. Prose runs
    /// (paragraph / heading / quote / list items), code, and an image's alt text and
    /// caption contribute; structural-only kinds (`List` and `Gallery` wrappers,
    /// `Separator`, `Embed`, `Custom`) do not (their prose, if any, rides on child
    /// blocks). Blocks are separated by newlines; a line break inside a block (a
    /// `\n` in a run, see [`InlineRun`]) stays a newline, which reads as the same
    /// whitespace.
    pub fn plaintext(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            block.push_plaintext(&mut out);
        }
        out.trim().to_owned()
    }

    /// The set of plugin ids referenced by [`Custom`](BlockKind::Custom) blocks
    /// anywhere in the tree.
    ///
    /// A custom block's rendered output is BAKED into the prerendered page HTML (the
    /// owning plugin may read its own configuration at render time via
    /// `fp_get_setting`), unlike site chrome which is composed live. The serve layer
    /// uses this to answer "which pages bake output from plugin X?" so a change to
    /// that plugin's `plugin.X.*` config can invalidate exactly those pages.
    ///
    /// A `BTreeSet` (deduped + ordered) so repeated uses of one plugin collapse and
    /// the result is deterministic for tests/logs. Note the asymmetry that governs
    /// the walk: OVER-collection would only cost a harmless cache rebuild, whereas
    /// UNDER-collection would leave a page serving stale baked HTML — so the
    /// recursion into `children` is UNCONDITIONAL (see [`Block::collect_plugin_ids`]).
    pub fn referenced_plugin_ids(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for block in &self.blocks {
            block.collect_plugin_ids(&mut ids);
        }
        ids
    }
}

impl Block {
    /// Append this block's reading text (then recurse into children) to `out`.
    fn push_plaintext(&self, out: &mut String) {
        match &self.kind {
            BlockKind::Paragraph { runs }
            | BlockKind::Heading { runs, .. }
            | BlockKind::Quote { runs } => {
                for run in runs {
                    out.push_str(&run.text);
                }
                out.push('\n');
            }
            BlockKind::Code { source, .. } => {
                out.push_str(source);
                out.push('\n');
            }
            BlockKind::Image { alt, caption, .. } => {
                if !alt.is_empty() {
                    out.push_str(alt);
                    out.push('\n');
                }
                if !caption.is_empty() {
                    for run in caption {
                        out.push_str(&run.text);
                    }
                    out.push('\n');
                }
            }
            // `List` / `Gallery` hold their items as children; `Separator` is a rule;
            // `Embed`/`Custom` carry no prose to index (a URL / opaque plugin payload).
            BlockKind::List { .. }
            | BlockKind::Gallery { .. }
            | BlockKind::Separator {}
            | BlockKind::Embed { .. }
            | BlockKind::Custom { .. } => {}
        }
        for child in &self.children {
            child.push_plaintext(out);
        }
    }

    /// Collect this block's plugin id (when it is a [`Custom`](BlockKind::Custom)
    /// block) then recurse into EVERY child, mirroring [`Block::push_plaintext`]'s
    /// traversal shape: the `for child in &self.children` recursion runs
    /// unconditionally AFTER inspecting `kind`. That is load-bearing — a `Custom`
    /// block can nest arbitrary blocks (including another plugin's `Custom` block)
    /// in its own `children`, and missing a nested plugin id would leave that
    /// plugin's page stale on a config change (the one failure this feature exists
    /// to prevent).
    fn collect_plugin_ids(&self, ids: &mut BTreeSet<String>) {
        if let BlockKind::Custom { plugin, .. } = &self.kind {
            ids.insert(plugin.clone());
        }
        for child in &self.children {
            child.collect_plugin_ids(ids);
        }
    }
}

/// A single block in the tree. `uid` is stable across edits.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Block {
    /// Stable per-block identifier (UUIDv7 string). Never reused, never
    /// reassigned on edit.
    pub uid: String,
    pub kind: BlockKind,
    /// Child blocks (e.g. list items, columns). Empty for leaf blocks.
    #[serde(default)]
    pub children: Vec<Block>,
}

/// The discriminant of a block. This is the *data* enum; the single
/// block->HTML dispatch lives in `ferropress-render` (NOT here — keeping the
/// data model render-agnostic is what makes "one renderer" enforceable).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlockKind {
    Paragraph {
        runs: Vec<InlineRun>,
    },
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
    },
    /// A picture from the media library, shown as a `<figure>`. Everything past
    /// `media` / `alt` is optional and serde-defaulted, so a tree written before
    /// those fields existed reads unchanged, and one that leaves them out writes
    /// back without them.
    Image {
        /// The referenced `Media`'s `uuid` (its unguessable, stable public handle) —
        /// NOT the sequential object id, so `/media/{media}` URLs aren't enumerable.
        /// A single URL-safe path segment; see [`crate::is_media_token`].
        media: String,
        alt: String,
        /// The figure's caption, as inline runs (marks, links and line breaks, like
        /// a paragraph). Empty: no caption.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        caption: Vec<InlineRun>,
        /// How the figure sits in the text column: one of [`IMAGE_ALIGNMENTS`]
        /// (`left` / `right` float beside the text, `center` centres it, `wide` /
        /// `full` break out of the column as far as the theme allows). `None`: the
        /// theme's default placement.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// The link the picture opens (wraps the `<img>` in an `<a>`). Must pass
        /// [`crate::is_safe_href`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        href: Option<String>,
        /// The width the picture is shown at, in CSS pixels, within
        /// [`IMAGE_WIDTH_RANGE`]. `None`: its natural width, capped by the column.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
    },
    /// A grid of pictures: its children are [`Image`](BlockKind::Image) blocks
    /// (each with its own alt, caption and link), and nothing else.
    Gallery {
        /// How many columns the grid has, within [`GALLERY_COLUMNS_RANGE`]. `None`:
        /// the theme's default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<u8>,
    },
    /// A thematic break between sections (`<hr>`). Holds nothing.
    Separator {},
    Quote {
        runs: Vec<InlineRun>,
    },
    List {
        ordered: bool,
    },
    Code {
        language: Option<String>,
        source: String,
    },
    Embed {
        provider: String,
        url: String,
    },
    /// Escape hatch for plugin-defined block types (Tier-1): carries an opaque
    /// JSON payload the owning plugin understands. Rendered via a plugin hook.
    ///
    /// The payload is opaque except for one key: an image the block shows is named
    /// by its media uuid under `"fp_media"` (a string, or an array of them), at any
    /// depth of `data`. Those are the images the media library counts as used here,
    /// that a save refuses if they don't exist, and that can't be deleted while the
    /// block holds them ([`crate::media_usage`]). An image named any other way is not
    /// seen as used, and can be deleted out from under the block.
    Custom {
        plugin: String,
        name: String,
        data: serde_json::Value,
    },
}

/// An inline text run with optional marks (bold/italic/link/…). Kept minimal;
/// the editor maps richer rinch inline state down to this.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InlineRun {
    pub text: String,
    #[serde(default)]
    pub marks: Vec<String>,
    /// Present when the run is a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

#[cfg(test)]
mod tests;
