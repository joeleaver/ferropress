//! Which converter made a conversion, and what an older one reported for the same body.
//!
//! The importer records, with each post and page it writes, the [`CONVERTER_VERSION`]
//! that converted it and the codes that conversion reported ([`Summary::codes`]). A re-run
//! whose source is unchanged converts the body again anyway (the fingerprint needs what
//! its references resolve to), so it can compare: a code the last conversion reported
//! that this one no longer does is something this converter now carries over that the
//! last one lost, and the entry is converted again (`docs/import.md`, *Re-running after
//! an upgrade*).
//!
//! Records written before versions were recorded hold none: they count as version 0,
//! the oldest converter, and what it reported is worked out from what changed since
//! ([`earlier_codes`]).
//!
//! **Bump [`CONVERTER_VERSION`] whenever the converter's output changes for some input**,
//! and teach [`earlier_codes`] what the version before reported where this one does
//! better, so records made by it can be judged without their codes.

use std::collections::BTreeSet;

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use super::Converted;

/// The converter this build has.
///
/// - **0**: every converter before versions were recorded (0.9.0 and older). Up to 0.8.0
///   it flattened columns, rows and spacers (`layout_flattened`); 0.9.0 made them
///   layouts but did not record its version.
/// - **1**: columns, rows and spacers become layouts (0.9.0's conversion), with the
///   version and codes recorded.
/// - **2**: each form (a form plugin's block or shortcode, a `<form>`) is removed whole
///   and reported once, as `form_found`, where version 1 reported its pieces under other
///   codes ([`FORM_CODES_BEFORE_2`]) and kept a bare `[contact-form]` as text.
/// - **3**: a Kindle Instant Preview card is the `kindle` embed of its card URL, only
///   its `asin` and `preview` kept, where version 2 kept the frame's whole URL under
///   the provider `read.amazon.com`. Both report `embed_from_iframe`, so no code tells
///   them apart and an unchanged entry is not converted again for it: the renderer
///   shows a card stored either way as the same frame (`ferropress_core::embed`).
/// - **4**: an external image declared 1×1 or 0×0 (a tracking pixel) is removed and
///   reported `tracking_pixel_dropped`, where version 3 made it a link to its URL and
///   reported `external_image` ([`superseded`]).
/// - **5**: buttons (`core/buttons`, `core/button`, their markup in HTML) become button
///   blocks, where version 4 kept each as a link in a paragraph and reported a group as
///   `layout_flattened` (a lone button not at all: see [`BUTTON_FLATTENED`]).
/// - **6**: a paragraph's or heading's alignment (the `has-text-align-*` class, the
///   `textAlign` attribute, an inline `text-align`, `align="…"`, `<center>`) is kept,
///   where version 5 dropped it without a word (see [`TEXT_ALIGN_DROPPED`]).
/// - **7**: a block's look maps to a block style the active theme declares (a
///   decorated column, row, columns block or group becomes a `card`; `is-style-<name>`
///   becomes `<name>`), where version 6 dropped a container's or an image's look without a
///   word and reported a button's (see [`STYLE_LOST`]).
/// - **8**: a Divi Builder body (`[et_pb_section]`…) becomes layouts, cells and blocks
///   (`super::divi`), where version 7 removed each of the builder's shortcodes, keeping
///   only their text, and reported each `shortcode_dropped` (see [`DIVI_FLATTENED`]).
/// - **9**: a link in text that opens a new window (`target="_blank"`) keeps it, where
///   version 8 dropped it without a word (see [`LINK_WINDOW_DROPPED`]).
/// - **10**: a media-and-text block becomes a layout of two cells, where version 9
///   flattened it (`layout_flattened`, see [`MEDIA_TEXT_FLATTENED`]); and a layout keeps
///   the wide or full width its block had, where version 9 dropped it without a word (see
///   [`LAYOUT_WIDTH_DROPPED`]).
/// - **11**: a paragraph's or heading's font size (the `fontSize` attribute, the
///   `has-<name>-font-size` class) is kept when the active theme declares a size of that
///   name, where version 10 dropped every size without a word (see [`FONT_SIZE_LOST`]).
///   A size that can't be kept is reported, as `font_size_dropped`.
/// - **12**: a Divi page with block markers left in it (`super::divi::page`) is read as Divi
///   content, where version 11 read the markers as blocks and lost the sections around them
///   (see [`DIVI_PAGE_MISREAD`]).
/// - **13**: an image shows the attachment the `<img>` names (its `wp-image-N` class, else
///   the file its `src` is), where version 12 put a caption's or block's `id` (a
///   `[caption]`'s, a `wp:image`'s, a media-and-text block's `mediaId`, an old gallery's
///   `data-id`) first and showed that picture without a word (see [`IMAGE_ID_OVERRIDDEN`]).
///   A disagreement is reported, as `image_id_mismatch`.
/// - **14**: the colours and fonts set on text (a text or background colour, a font,
///   `<font size>`) are reported, once per body, as `style_dropped`, where version 13
///   dropped them without a word. Nothing more is carried over, so an entry is not
///   converted again for it.
/// - **15**: the colour words are drawn in is kept, as the active theme's colour of the
///   slug's name or as the exact colour (`super::text_color`), where version 14 reported
///   it as `style_dropped` with the fonts and backgrounds (see [`TEXT_COLOR_LOST`]).
/// - **16**: the read-more break (`<!--more-->`, the `core/more` block) is kept, between
///   two top-level blocks, ending a paragraph it is in (`super::more`), where version 15
///   removed every one and reported `more_tag`. One that can't be kept (a second, one
///   inside another block) is reported as `more_dropped` ([`renamed_codes`]).
/// - **17**: the Lightbox Block plugin's gallery (`lbb/lightbox`, `super::lightbox`)
///   becomes a gallery of its pictures, where version 16 left the block out
///   (`block_unsupported`; see [`LIGHTBOX_LOST`]).
/// - **18**: a picture that enlarges on click (an image block's `"lightbox":{"enabled":true}`,
///   a gallery's `"linkTo":"lightbox"`, a Lightbox Block gallery) enlarges, where version 17
///   and older dropped the setting without a word, and version 17 linked a Lightbox Block
///   gallery's pictures to their files (see [`ENLARGE_DROPPED`]).
/// - **19**: a link's words keep only a colour set on the `<a>` or inside it, or else their
///   block's own *Link* colour, as the old site drew them, where versions 15 to 18 put a
///   colour from around the link on them, and dropped the *Link* colour, without a word;
///   and `unset` and `revert`, which those took for no colour, are the colour around the
///   element (a link's `revert` is the browser's own), as `inherit` is wherever it stands (see [`LINK_COLOR_FORCED`]).
pub const CONVERTER_VERSION: u64 = 19;

/// What converters 15 to 18 did with a link inside coloured text: they put the text's colour
/// on the link's words, which hid the theme's link colour, or its block's. They never reported
/// it; [`earlier_codes`] assumes it for a body in which this converter gives some words
/// another colour than they did, or none, so a re-run converts that entry again. Converters
/// before 15 kept no colour at all.
pub const LINK_COLOR_FORCED: &str = "link_color_forced";

/// What a converter before version 17 lost of a Lightbox Block gallery: all of it. It
/// reported `block_unsupported`, which this converter still reports for another block in
/// the same body, so that code can't tell; [`earlier_codes`] assumes this one for a body
/// this converter reads such a gallery in, so a re-run converts that entry again.
pub const LIGHTBOX_LOST: &str = "lightbox_lost";

/// What a converter before version 16 reported for every read-more break, kept or not:
/// this one reports a break it removes as `more_dropped` ([`renamed_codes`]) and keeps
/// the first top-level one without a word.
pub const MORE_TAG: &str = "more_tag";

/// What a converter before version 15 lost when it dropped the colour of words. Version 14
/// reported it as `style_dropped`, which this converter still reports for a font or a
/// background in the same body, so that code can't tell (and older ones never reported
/// it); [`earlier_codes`] assumes this one for a body this converter keeps a text colour
/// in, so a re-run converts that entry again.
pub const TEXT_COLOR_LOST: &str = "text_color_lost";

/// What a converter before version 13 did with an image whose caption or block names
/// another attachment than the image itself: it showed the other one. It never reported
/// it; [`earlier_codes`] assumes it for a body in which this converter shows another
/// picture than that converter did, so a re-run converts that entry again.
pub const IMAGE_ID_OVERRIDDEN: &str = "image_id_overridden";

/// What a converter before version 12 lost of a Divi page with block markers left in it: its
/// rows, columns and modules. It reported `shortcode_dropped` for some of them, which this
/// converter still reports for another plugin's shortcode in the same body, so that code
/// can't tell; [`earlier_codes`] assumes this one for a body this converter takes such
/// markers out of, so a re-run converts that entry again.
pub const DIVI_PAGE_MISREAD: &str = "divi_page_misread";

/// What a converter before version 9 lost when it dropped a text link's new window. It
/// never reported it; [`earlier_codes`] assumes it for a body this converter keeps such a
/// link in, so a re-run converts that entry again.
pub const LINK_WINDOW_DROPPED: &str = "link_window_dropped";

/// What a converter before version 10 lost of a media-and-text block: its arrangement. It
/// reported `layout_flattened`, which this converter still reports for another block in
/// the same body, so that code can't tell; [`earlier_codes`] assumes this one for a body
/// this converter makes a layout of such a block in, so a re-run converts it again.
pub const MEDIA_TEXT_FLATTENED: &str = "media_text_flattened";

/// What a converter before version 10 lost when it dropped a wide or full layout's width.
/// It never reported it; [`earlier_codes`] assumes it for a body this converter keeps
/// such a width in, so a re-run converts that entry again.
pub const LAYOUT_WIDTH_DROPPED: &str = "layout_width_dropped";

/// What a converter before version 8 lost of a Divi Builder body: its sections, rows,
/// columns and modules, each removed (`shortcode_dropped`) and only their text kept. It
/// reported `shortcode_dropped`, which this converter still reports for another plugin's
/// shortcode in the same body, so that code can't tell; [`earlier_codes`] assumes this
/// one for a body this converter reads as Divi content, so a re-run converts that entry
/// again.
pub const DIVI_FLATTENED: &str = "divi_flattened";

/// What a converter before version 7 lost of a look this converter keeps as a block
/// style. It never reported a container's (and reported a button's as `style_dropped`,
/// which this converter still reports for what else a body loses, so that code can't
/// tell); [`earlier_codes`] assumes this one for a body this converter gives a style,
/// so a re-run converts that entry again.
pub const STYLE_LOST: &str = "style_lost";

/// What a converter before version 5 lost when it turned a button into a link in a
/// paragraph. It never reported it; [`earlier_codes`] assumes it for a body this
/// converter makes a button of, so a re-run converts that entry again.
pub const BUTTON_FLATTENED: &str = "button_flattened";

/// What a converter before version 6 lost when it dropped a paragraph's or heading's
/// alignment. It never reported it; [`earlier_codes`] assumes it for a body this
/// converter keeps an alignment in, so a re-run converts that entry again.
pub const TEXT_ALIGN_DROPPED: &str = "text_align_dropped";

/// What a converter before version 11 lost when it dropped a paragraph's or heading's font
/// size. It never reported it; [`earlier_codes`] assumes it for a body this converter
/// keeps a size in, so a re-run converts that entry again.
pub const FONT_SIZE_LOST: &str = "font_size_lost";

/// What a converter before version 18 lost when it dropped "enlarge on click" from an image
/// or a gallery. It never reported it; [`earlier_codes`] assumes it for a body this
/// converter keeps one in, so a re-run converts that entry again.
pub const ENLARGE_DROPPED: &str = "enlarge_dropped";

/// The codes a converter before version 2 reported a form's pieces under, which this
/// one reports as `form_found`: the same loss, named differently.
pub const FORM_CODES_BEFORE_2: [&str; 5] = [
    "shortcode_dropped",
    "shortcode_kept_as_text",
    "block_from_html",
    "block_unsupported",
    "element_dropped",
];

/// What a re-run compares of a conversion: the codes it reported, each once (what it
/// could not carry over exactly), and whether its tree holds a layout or a spacer, a
/// button.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub codes: BTreeSet<&'static str>,
    pub holds_layout: bool,
    pub holds_button: bool,
    /// A paragraph or heading with an alignment.
    pub holds_text_align: bool,
    /// A block wearing a theme style.
    pub holds_style: bool,
    /// Divi Builder content, read as the builder's layout.
    pub holds_divi: bool,
    /// Divi content with block markers left in it, taken out.
    pub holds_divi_markers: bool,
    /// A link in text that opens a new window.
    pub holds_window_link: bool,
    /// A media-and-text block, made a layout.
    pub holds_media_text: bool,
    /// A layout wider than the text.
    pub holds_layout_width: bool,
    /// A paragraph or heading with a font size.
    pub holds_font_size: bool,
    /// An image showing another picture than a converter before version 13 showed.
    pub holds_repicked_image: bool,
    /// Words in a colour.
    pub holds_text_color: bool,
    /// A read-more break.
    pub holds_more: bool,
    /// A Lightbox Block gallery, read.
    pub holds_lightbox: bool,
    /// An image or gallery that enlarges on click.
    pub holds_enlarge: bool,
    /// Words, a link's as a rule, in another colour than converters 15 to 18 gave them.
    pub holds_moved_color: bool,
}

impl Summary {
    pub fn of(converted: &Converted) -> Self {
        Summary {
            codes: converted.issues.iter().map(|i| i.code).collect(),
            holds_layout: holds_layout(&converted.tree),
            holds_button: holds(&converted.tree.blocks, &|k| {
                matches!(k, BlockKind::Button { .. })
            }),
            holds_text_align: holds(&converted.tree.blocks, &|k| {
                matches!(
                    k,
                    BlockKind::Paragraph { align: Some(_), .. }
                        | BlockKind::Heading { align: Some(_), .. }
                )
            }),
            holds_style: holds_styled(&converted.tree.blocks),
            holds_divi: converted.divi,
            holds_divi_markers: converted.divi_markers,
            holds_window_link: holds(&converted.tree.blocks, &|k| {
                text_runs(k).iter().any(|r| r.new_window)
            }),
            holds_media_text: converted.media_text,
            holds_layout_width: holds(&converted.tree.blocks, &|k| {
                matches!(k, BlockKind::Layout { width: Some(_), .. })
            }),
            holds_font_size: holds(&converted.tree.blocks, &|k| {
                matches!(
                    k,
                    BlockKind::Paragraph {
                        font_size: Some(_),
                        ..
                    } | BlockKind::Heading {
                        font_size: Some(_),
                        ..
                    }
                )
            }),
            holds_repicked_image: converted.image_repicked,
            holds_text_color: holds(&converted.tree.blocks, &|k| {
                text_runs(k).iter().any(|r| r.color.is_some())
            }),
            holds_more: converted.tree.more_at().is_some(),
            holds_lightbox: converted.lightbox,
            holds_moved_color: converted.link_color_moved,
            holds_enlarge: holds(&converted.tree.blocks, &|k| {
                matches!(
                    k,
                    BlockKind::Image { enlarge: true, .. }
                        | BlockKind::Gallery { enlarge: true, .. }
                )
            }),
        }
    }
}

/// What the converter of `version` reported for a body this converter converts as
/// `now`, as far as is known from what each version changed, together with the losses
/// it never reported (a re-run reads those as reported, beside a record's own codes:
/// [`BUTTON_FLATTENED`], [`TEXT_ALIGN_DROPPED`], [`STYLE_LOST`], [`DIVI_FLATTENED`],
/// [`LINK_WINDOW_DROPPED`], [`MEDIA_TEXT_FLATTENED`], [`LAYOUT_WIDTH_DROPPED`],
/// [`FONT_SIZE_LOST`], [`DIVI_PAGE_MISREAD`], [`IMAGE_ID_OVERRIDDEN`],
/// [`TEXT_COLOR_LOST`], [`LIGHTBOX_LOST`], [`ENLARGE_DROPPED`],
/// [`LINK_COLOR_FORCED`]), and [`MORE_TAG`] for a break this converter keeps, which
/// converters before 16 reported. `stored` is the tree
/// that conversion wrote, when it is still as written (the record's stamp matches): it tells
/// a version-0 record made by 0.9.0 (already holding layouts) from one made by an older
/// converter. `None` predicts the most an older converter can have lost.
pub fn earlier_codes(
    version: u64,
    now: &Summary,
    stored: Option<&BlockTree>,
) -> BTreeSet<&'static str> {
    let mut codes = now.codes.clone();
    if version == 0 && now.holds_layout && !stored.is_some_and(holds_layout) {
        // Up to 0.8.0 every column, row and spacer was flattened, with this note.
        codes.insert("layout_flattened");
    }
    if version < 5 && now.holds_button {
        codes.insert(BUTTON_FLATTENED);
    }
    if version < 6 && now.holds_text_align {
        codes.insert(TEXT_ALIGN_DROPPED);
    }
    if version < 7 && now.holds_style {
        codes.insert(STYLE_LOST);
    }
    if version < 8 && now.holds_divi {
        codes.insert(DIVI_FLATTENED);
    }
    if version < 9 && now.holds_window_link {
        codes.insert(LINK_WINDOW_DROPPED);
    }
    if version < 10 && now.holds_media_text {
        codes.insert(MEDIA_TEXT_FLATTENED);
    }
    if version < 10 && now.holds_layout_width {
        codes.insert(LAYOUT_WIDTH_DROPPED);
    }
    if version < 11 && now.holds_font_size {
        codes.insert(FONT_SIZE_LOST);
    }
    if version < 12 && now.holds_divi_markers {
        codes.insert(DIVI_PAGE_MISREAD);
    }
    if version < 13 && now.holds_repicked_image {
        codes.insert(IMAGE_ID_OVERRIDDEN);
    }
    if version < 15 && now.holds_text_color {
        codes.insert(TEXT_COLOR_LOST);
    }
    if version < 16 && now.holds_more {
        codes.insert(MORE_TAG);
    }
    if version < 17 && now.holds_lightbox {
        codes.insert(LIGHTBOX_LOST);
    }
    if version < 18 && now.holds_enlarge {
        codes.insert(ENLARGE_DROPPED);
    }
    if (15..19).contains(&version) && now.holds_moved_color {
        codes.insert(LINK_COLOR_FORCED);
    }
    codes
}

/// The codes converter `version` reported that this one (`now`) reports under another
/// code, for the same loss: their absence now is not this converter doing better, so a
/// re-run does not convert an entry again for it. Before version 2 a form's pieces were
/// reported under [`FORM_CODES_BEFORE_2`]; a body where this converter finds a form
/// (`form_found`) may lose those codes without carrying anything more over. (Version 2
/// changed only how forms are converted, so on an unchanged body no other piece can
/// have stopped reporting one of them.) Before version 16 every read-more break was
/// [`MORE_TAG`]; a body where this converter keeps none but removes one (`more_dropped`)
/// carries nothing more over.
pub fn renamed_codes(version: u64, now: &Summary) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    if version < 2 && now.codes.contains(crate::report::FORM_FOUND) {
        out.extend(FORM_CODES_BEFORE_2);
    }
    if version < 16 && !now.holds_more && now.codes.contains(super::more::MORE_DROPPED) {
        out.insert(MORE_TAG);
    }
    out
}

/// What converter `version` reported, for something in a body this converter (`now`)
/// carries over better and reports under a code of its own, each as the old code with
/// what it was for after a space (`external_image (for a tracking pixel)`). The old
/// code may still be reported for something else in the body, so its absence cannot
/// tell; the new code does, and a re-run converts the entry again for it. Before
/// version 4 a tracking pixel was an `external_image`.
pub fn superseded(version: u64, now: &Summary) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    if version < 4 && now.codes.contains(crate::report::TRACKING_PIXEL_DROPPED) {
        out.insert("external_image (for a tracking pixel)");
    }
    out
}

/// Whether a tree holds a layout or a spacer anywhere: what only version 1 makes.
pub fn holds_layout(tree: &BlockTree) -> bool {
    holds(&tree.blocks, &|k| {
        matches!(k, BlockKind::Layout { .. } | BlockKind::Spacer { .. })
    })
}

/// Whether `blocks`, or any block inside them, wears a style.
fn holds_styled(blocks: &[Block]) -> bool {
    blocks
        .iter()
        .any(|b| b.style.is_some() || holds_styled(&b.children))
}

/// The inline text a block of this kind holds (an image's is its caption).
fn text_runs(kind: &BlockKind) -> &[InlineRun] {
    match kind {
        BlockKind::Paragraph { runs, .. }
        | BlockKind::Heading { runs, .. }
        | BlockKind::Quote { runs }
        | BlockKind::Image { caption: runs, .. } => runs,
        _ => &[],
    }
}

/// Whether `blocks`, or any block inside them, is of a kind `is` picks.
fn holds(blocks: &[Block], is: &dyn Fn(&BlockKind) -> bool) -> bool {
    blocks.iter().any(|b| is(&b.kind) || holds(&b.children, is))
}
