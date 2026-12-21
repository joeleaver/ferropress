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

mod color;
mod css_color;
mod form;
mod form_budget;
mod form_validate;
mod more;
mod size;
mod style;
mod validate;

pub use color::{COLOR_NAME_MAX, TextColor, is_color_name, is_hex_color, is_text_color};
pub use css_color::exact_css_color;
pub use form::{
    CHOICE_OPTIONS_MAX, CHOICE_VALUE_MAX, ChoiceDisplay, ChoiceOption, DATE_MAX_LEN, EMAIL_MAX_LEN,
    FIELD_HELP_MAX, FIELD_LABEL_MAX, FIELD_NAME_MAX, FIELD_PLACEHOLDER_MAX, FieldControl,
    HIDDEN_VALUE_MAX, NUMBER_MAX_LEN, RESERVED_FIELD_PREFIX, TEL_MAX_LEN, TEXT_AUTOCOMPLETE,
    TEXT_MAX_LEN_CAP, TEXT_MAX_LEN_DEFAULT, TEXTAREA_MAX_LEN_CAP, TEXTAREA_MAX_LEN_DEFAULT,
    TEXTAREA_ROWS_RANGE, URL_MAX_LEN, is_choice_value, is_field_name, is_iso_date,
};
pub use form_budget::{
    FORM_BODY_MAX, FORM_CHOICE_OPTIONS_MAX, FORM_FIELDS_MAX, FORM_KEYS_MAX, FORM_RESERVED_MAX,
    FieldCost, FormBodyBudget, form_body_worst_case,
};
pub use more::{MORE_TEXT_MAX, MORE_TEXT_RULE, is_more_text};
pub use size::{CssSize, Number, SizeUse, Unit};
pub use style::{STYLE_NAME_MAX, STYLED_KINDS, is_font_size_name, is_style_name, takes_style};

/// The values [`BlockKind::Image`]'s `align` may take.
pub const IMAGE_ALIGNMENTS: [&str; 5] = ["left", "right", "center", "wide", "full"];

/// The values [`BlockKind::Button`]'s `align` may take: where the button sits in the
/// text column.
pub const BUTTON_ALIGNMENTS: [&str; 3] = ["left", "center", "right"];

/// The values a [`BlockKind::Paragraph`]'s or [`BlockKind::Heading`]'s `align` may
/// take: how its lines sit in the text column.
pub const TEXT_ALIGNMENTS: [&str; 4] = ["left", "center", "right", "justify"];

/// The widths, in CSS pixels, [`BlockKind::Image`]'s `width` may take.
pub const IMAGE_WIDTH_RANGE: RangeInclusive<u32> = 1..=10_000;

/// Where the enlarge-on-click script is served: the overlay that opens a picture whose
/// image or gallery has `enlarge` set. A page loads it only when it shows such a picture.
pub const ENLARGE_SCRIPT_PATH: &str = "/_fp/enlarge.js";

/// The column counts [`BlockKind::Gallery`]'s `columns` may take.
pub const GALLERY_COLUMNS_RANGE: RangeInclusive<u8> = 1..=8;

/// The number of cells a [`BlockKind::Layout`] may hold.
pub const LAYOUT_CELLS_RANGE: RangeInclusive<usize> = 1..=12;

/// How deep layouts may nest: a layout inside a cell of a layout is depth 2. Deeper
/// is refused on save, so a page's layout stays something a reader's screen (and an
/// author's editor) can draw.
pub const LAYOUT_DEPTH_MAX: usize = 4;

/// The values a [`BlockKind::Layout`]'s `justify` may take: how its cells share the
/// row's space along it when they don't fill it (CSS `justify-content`).
pub const LAYOUT_JUSTIFY: [&str; 6] = [
    "start",
    "center",
    "end",
    "space-between",
    "space-around",
    "space-evenly",
];

/// The values a layout's `align` (and a cell's own `align`) may take: where a cell
/// sits across the row when it is shorter than the row (CSS `align-items` /
/// `align-self`). `stretch`, the default, makes every cell as tall as the row.
pub const LAYOUT_ALIGN: [&str; 4] = ["start", "center", "end", "stretch"];

/// The values a layout's `stack` may take: the breakpoint at and below which its
/// cells stack, one above the next, full width. `never` keeps them side by side on
/// every screen. The breakpoints are named, not sized: the theme says how wide
/// `medium` and `narrow` are (see `docs/themes.md`).
pub const LAYOUT_STACK: [&str; 3] = ["never", "medium", "narrow"];

/// A layout's `stack` when it leaves it out: stack on narrow screens (phones), as
/// WordPress's columns do by default.
pub const LAYOUT_STACK_DEFAULT: &str = "narrow";

/// The values a layout's `width` may take: how far it reaches past the text column.
/// Named as an image's are ([`IMAGE_ALIGNMENTS`]); the theme says how wide each is.
pub const LAYOUT_WIDTHS: [&str; 2] = ["wide", "full"];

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
    /// caption, and a button's label contribute; structural-only kinds (`List` and `Gallery` wrappers,
    /// `Separator`, `More`, `Embed`, `Custom`) do not (their prose, if any, rides on child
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

    /// The uuids of the forms [`FormEmbed`](BlockKind::FormEmbed) blocks anywhere in the
    /// tree show: what the form usage index records for the post, page or widget holding
    /// the tree ([`crate::form_usage`]). The walk recurses into every child, like
    /// [`Self::referenced_plugin_ids`], so an embed in a layout cell is found.
    pub fn referenced_forms(&self) -> BTreeSet<String> {
        fn walk(block: &Block, out: &mut BTreeSet<String>) {
            if let BlockKind::FormEmbed { form } = &block.kind {
                out.insert(form.clone());
            }
            for child in &block.children {
                walk(child, out);
            }
        }
        let mut out = BTreeSet::new();
        for block in &self.blocks {
            walk(block, &mut out);
        }
        out
    }
}

impl Block {
    /// Append this block's reading text (then recurse into children) to `out`.
    fn push_plaintext(&self, out: &mut String) {
        match &self.kind {
            BlockKind::Paragraph { runs, .. }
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
            BlockKind::Button { label, .. } => {
                out.push_str(label);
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
            // `List` / `Gallery` / `Layout` / `Cell` hold their content as children;
            // `Separator` is a rule, `More` a break, and `Spacer` empty space;
            // `Embed`/`Custom` carry no prose to index (a URL / opaque plugin payload).
            BlockKind::List { .. }
            | BlockKind::Gallery { .. }
            | BlockKind::Layout { .. }
            | BlockKind::Cell { .. }
            | BlockKind::Spacer { .. }
            | BlockKind::Separator {}
            | BlockKind::More { .. }
            | BlockKind::Embed { .. }
            | BlockKind::Custom { .. } => {}
            // A form's inputs are not reading text (a field's label is the form's, not
            // the page's), and an embed only names a form.
            BlockKind::FormField { .. }
            | BlockKind::FormSubmit { .. }
            | BlockKind::FormEmbed { .. } => {}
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
    /// The theme style this block wears, by name (`card`): the theme declares its
    /// styles and draws them; the block renders a `fp-style-<name>` class. Only the
    /// kinds in [`STYLED_KINDS`] take one, and a name follows [`is_style_name`].
    /// Absent: the theme's plain look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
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
        /// How its lines sit: one of [`TEXT_ALIGNMENTS`]. `None`: the theme's
        /// default. Serde-defaulted, so a tree written before it existed reads
        /// unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// How large its text is: the name of a font size the theme declares
        /// (`[[font_sizes]]`), which its CSS draws. `None`: the theme's own size. A
        /// name the active theme lacks is kept and shows at that size. It follows
        /// [`is_font_size_name`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_size: Option<String>,
    },
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
        /// As a paragraph's `align`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// As a paragraph's `font_size`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_size: Option<String>,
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
        /// Whether clicking the picture enlarges it: opens it full size in an overlay
        /// (WordPress's "enlarge on click"). The picture then links to its own full-size
        /// file, which is what a visitor without JavaScript gets. An image that enlarges
        /// links nowhere else, so it has no `href` (`BlockTree::validate` refuses both).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enlarge: bool,
    },
    /// A grid of pictures: its children are [`Image`](BlockKind::Image) blocks
    /// (each with its own alt, caption and link), and nothing else.
    Gallery {
        /// How many columns the grid has, within [`GALLERY_COLUMNS_RANGE`]. `None`:
        /// the theme's default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<u8>,
        /// Whether its pictures enlarge on click (as an image's `enlarge`), and the overlay
        /// steps through them with next and previous. A picture with a link of its own
        /// keeps its link and is left out of the overlay.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        enlarge: bool,
    },
    /// A thematic break between sections (`<hr>`). Holds nothing.
    Separator {},
    /// The read-more break (WordPress's `<!--more-->`): a listing shows the body before
    /// it, and the post's own page shows nothing here but an anchor for "Continue
    /// reading" to land on. Only at the top level of a body, at most one, and holds
    /// nothing (see `block::more`).
    More {
        /// The "Continue reading" link's own words (`<!--more Keep reading-->`), plain
        /// text ([`is_more_text`]). `None`: the theme's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A row of cells laid out side by side: columns, a media-and-text split, a row of
    /// buttons, a card grid. Its children are [`Cell`](BlockKind::Cell) blocks
    /// ([`LAYOUT_CELLS_RANGE`] of them) and nothing else; each cell holds any blocks,
    /// layouts included (down to [`LAYOUT_DEPTH_MAX`]).
    ///
    /// **Why cells, not sizes on the layout.** A cell's size, alignment and content
    /// belong together: moving a cell moves all three, and a cell can hold several
    /// blocks (a heading, a paragraph and an image make one column). A list of sizes
    /// on the layout, matched to its children by position, would come apart on the
    /// first reorder.
    ///
    /// Every field is optional, and left out means the theme's default. Sizes are
    /// strings in [`SizeUse`]'s grammar, never CSS copied into the page.
    Layout {
        /// The space between cells side by side ([`SizeUse::Gap`]). `None`: the theme's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<String>,
        /// The space between rows, when cells wrap or stack ([`SizeUse::Gap`]).
        /// `None`: the same as `gap`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row_gap: Option<String>,
        /// How the cells share the row when they don't fill it: one of
        /// [`LAYOUT_JUSTIFY`]. `None`: `start`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        justify: Option<String>,
        /// Where the cells sit across the row: one of [`LAYOUT_ALIGN`]. `None`:
        /// `stretch`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// Whether cells that don't fit on one row wrap onto the next (each keeping
        /// its size) rather than shrinking to fit.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wrap: bool,
        /// The breakpoint at and below which the cells stack: one of
        /// [`LAYOUT_STACK`]. `None`: [`LAYOUT_STACK_DEFAULT`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
        /// How far the layout reaches past the text column: one of
        /// [`LAYOUT_WIDTHS`]. `None`: as wide as the text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<String>,
    },
    /// One cell of a [`Layout`](BlockKind::Layout), and only ever a layout's child. Its
    /// children are its content: any blocks, in order. It may be empty (a blank
    /// column holds its space).
    Cell {
        /// Its size along the row ([`SizeUse::Track`]): a share of the free space
        /// (`2fr`), a percentage of the row (`33.33%`), a length (`240px`), or
        /// `auto` (as wide as its content). `None`: an equal share (`1fr`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        /// Its size on `medium` screens and below, when the layout isn't stacked
        /// there. `None`: `size`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size_medium: Option<String>,
        /// Its size on `narrow` screens, when the layout isn't stacked there.
        /// `None`: `size_medium`, else `size`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size_narrow: Option<String>,
        /// Where it sits across the row, overriding the layout's `align`: one of
        /// [`LAYOUT_ALIGN`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
    },
    /// Empty vertical space, `height` tall ([`SizeUse::Height`]). Holds nothing.
    Spacer {
        height: String,
    },
    /// A call to action: a link drawn as a button (`<a class="fp-button">`). Holds
    /// nothing. Several buttons side by side are a [`Layout`](BlockKind::Layout) of
    /// cells, one button each.
    Button {
        /// What the button says, plain text. Required and not blank.
        label: String,
        /// Where it goes. Required, and must pass [`crate::is_safe_href`] (http(s),
        /// mailto, or a link within the site).
        href: String,
        /// Where it sits in the text column: one of [`BUTTON_ALIGNMENTS`]. `None`:
        /// the theme's default (usually the start of the line).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        /// Open the link in a new window or tab (`target="_blank"`, with
        /// `rel="noopener"`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new_window: bool,
    },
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
    /// One input of a form ([`FieldControl`] says which). Valid only inside a form's
    /// body ([`BlockTree::validate_form_body`]), anywhere in it, layouts included.
    /// Holds no children.
    FormField {
        /// The machine name: the key the value is posted and stored under.
        /// `[a-z][a-z0-9_]{0,62}`, unique within the form, never starting `fp_`
        /// ([`is_field_name`]). Independent of the label: relabelling a field keeps
        /// its name, so its stored values stay one column.
        name: String,
        /// The visible label. Required and non-empty (accessibility).
        label: String,
        /// Render the label visually hidden (still read by screen readers).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        label_hidden: bool,
        /// Help text under the control, plain.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        help: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        required: bool,
        /// The kind of input and its own rules.
        control: FieldControl,
    },
    /// The form's submit button. Exactly one per form body. Holds no children.
    FormSubmit {
        label: String,
    },
    /// Shows a form (a `Form` entity, `docs/design/forms.md` 1.1) in a post, page or any
    /// block body except a form's own. Holds no children.
    FormEmbed {
        /// The form's `uuid`.
        form: String,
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
    /// Open the link in a new window or tab (`target="_blank"`, with
    /// `rel="noopener"`), as a button's `new_window`. Says nothing on a run that is
    /// not a link. Serde-defaulted and left out when false, so a run written before it
    /// existed reads and writes back unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_window: bool,
    /// The text's colour: a theme colour's name or an exact `#rrggbb[aa]` colour (see
    /// [`TextColor`]). `None`: the theme's own. Serde-defaulted and left out when
    /// `None`, so a run written before it existed reads and writes back unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[cfg(test)]
mod button_tests;
#[cfg(test)]
mod color_tests;
#[cfg(test)]
mod enlarge_tests;
#[cfg(test)]
mod font_size_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod more_tests;
#[cfg(test)]
mod tests;
