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
//! tells a gallery's images apart by it). A layout holds only cells, a cell sits
//! only in a layout, layouts nest at most [`LAYOUT_DEPTH_MAX`] deep, and every
//! size is checked against its grammar ([`SizeUse`]). The error names the block by its path
//! (`blocks[2].children[0]`) so an author or agent can find it.

use std::collections::HashMap;

use super::color::COLOR_RULE;
use super::{
    BUTTON_ALIGNMENTS, Block, BlockKind, BlockTree, GALLERY_COLUMNS_RANGE, IMAGE_ALIGNMENTS,
    IMAGE_WIDTH_RANGE, InlineRun, LAYOUT_ALIGN, LAYOUT_CELLS_RANGE, LAYOUT_DEPTH_MAX,
    LAYOUT_JUSTIFY, LAYOUT_STACK, LAYOUT_WIDTHS, STYLE_NAME_MAX, STYLED_KINDS, SizeUse,
    TEXT_ALIGNMENTS, is_font_size_name, is_style_name, is_text_color, takes_style,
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
    /// - a `more` (the read-more break) is at the top level, outside a form's body, the
    ///   only one there, with no children, and its `text`, when set, is
    ///   [plain link text](super::is_more_text);
    /// - a `layout` holds [`LAYOUT_CELLS_RANGE`] blocks, all of them `cell`s; its
    ///   `gap` and `row_gap` parse as [`SizeUse::Gap`], `justify` is one of
    ///   [`LAYOUT_JUSTIFY`], `align` one of [`LAYOUT_ALIGN`], `stack` one of
    ///   [`LAYOUT_STACK`], `width` one of [`LAYOUT_WIDTHS`]; and it sits inside at most
    ///   `LAYOUT_DEPTH_MAX - 1` other layouts;
    /// - a `cell` is a layout's child, its sizes parse as [`SizeUse::Track`] and its
    ///   `align` is one of [`LAYOUT_ALIGN`];
    /// - a `spacer`'s `height` parses as [`SizeUse::Height`], and it has no children;
    /// - a `button`'s `label` is not blank, its `href` is non-empty and passes
    ///   [`crate::is_safe_href`], its `align` is one of [`BUTTON_ALIGNMENTS`], and it
    ///   has no children;
    /// - a `paragraph`'s or `heading`'s `align`, when set, is one of
    ///   [`TEXT_ALIGNMENTS`], and its `font_size`, when set, a
    ///   [font size's name](is_font_size_name);
    /// - every inline run's `color` (in a paragraph, heading, quote or image caption),
    ///   when set, is a [text colour](is_text_color);
    /// - no two blocks anywhere in the tree share a `uid`.
    /// - a `form_field` or `form_submit` is refused: they belong only in a form's body,
    ///   which [`Self::validate_form_body`] checks; a `form_embed` names a form by a
    ///   uuid-shaped token (whether that form exists is the save service's check).
    pub fn validate(&self) -> Result<()> {
        self.validate_within(Within::default())
    }

    /// [`Self::validate`]'s walk, starting from `within`.
    pub(super) fn validate_within(&self, within: Within) -> Result<()> {
        for (i, block) in self.blocks.iter().enumerate() {
            block.validate(&format!("blocks[{i}]"), within)?;
        }
        self.validate_one_more()?;
        let mut seen = HashMap::new();
        for (i, block) in self.blocks.iter().enumerate() {
            block.unique_uids(&format!("blocks[{i}]"), &mut seen)?;
        }
        Ok(())
    }
}

pub(super) fn invalid(path: &str, what: &str, detail: String) -> CoreError {
    CoreError::Validation(format!("{path} ({what}): {detail}"))
}

/// Where a block sits, for the rules that depend on its parent.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Within {
    /// Its parent is a `layout`.
    pub(super) layout: bool,
    /// How many layouts enclose it.
    pub(super) layouts: usize,
    /// It is in a form's body ([`BlockTree::validate_form_body`]), at any depth.
    pub(super) in_form: bool,
    /// It is inside another block, not at the top level of the body.
    pub(super) nested: bool,
}

/// Refuse `value` unless it is one of `allowed`.
pub(super) fn one_of(
    path: &str,
    what: &str,
    field: &str,
    value: &str,
    allowed: &[&str],
) -> Result<()> {
    if allowed.contains(&value) {
        return Ok(());
    }
    Err(invalid(
        path,
        what,
        format!("{field} {value:?} is not one of {}", allowed.join(", ")),
    ))
}

/// Refuse `value` unless it parses as a size for `use_`.
fn size(path: &str, what: &str, field: &str, value: &str, use_: SizeUse) -> Result<()> {
    use_.parse(value)
        .map(|_| ())
        .map_err(|why| invalid(path, what, format!("{field}: {why}")))
}

impl Block {
    /// Every inline run's `color`, when set, is a [text colour](is_text_color).
    fn validate_run_colors(&self, path: &str) -> Result<()> {
        let runs: &[InlineRun] = match &self.kind {
            BlockKind::Paragraph { runs, .. }
            | BlockKind::Heading { runs, .. }
            | BlockKind::Quote { runs } => runs,
            BlockKind::Image { caption, .. } => caption,
            _ => return Ok(()),
        };
        match runs
            .iter()
            .filter_map(|r| r.color.as_deref())
            .find(|c| !is_text_color(c))
        {
            Some(color) => Err(invalid(
                path,
                self.kind.type_name(),
                format!("color {color:?} is not a text colour: {COLOR_RULE}"),
            )),
            None => Ok(()),
        }
    }

    /// A style, when set, is a [style name](is_style_name) on a kind that
    /// [takes one](takes_style).
    fn validate_style(&self, path: &str) -> Result<()> {
        let Some(style) = &self.style else {
            return Ok(());
        };
        let what = self.kind.type_name();
        if !takes_style(what) {
            return Err(invalid(
                path,
                what,
                format!(
                    "a {what} takes no style; only {} blocks do",
                    STYLED_KINDS.join(", ")
                ),
            ));
        }
        if !is_style_name(style) {
            return Err(invalid(
                path,
                what,
                format!(
                    "style {style:?} is not a style name: lowercase letters and digits \
                     joined by single hyphens, at most {STYLE_NAME_MAX} bytes"
                ),
            ));
        }
        Ok(())
    }

    /// This block's rules, then its children's. The walk recurses once per level of
    /// nesting, so it holds nothing but the walk: the rules are
    /// [`Self::validate_own`]'s, kept out of this frame (a debug build gives every
    /// local of every arm a slot of its own, and a deep tree pays for each at each
    /// level).
    fn validate(&self, path: &str, within: Within) -> Result<()> {
        if self.validate_own(path, within)? {
            return Ok(());
        }
        let within = Within {
            layout: false,
            nested: true,
            ..within
        };
        for (i, child) in self.children.iter().enumerate() {
            child.validate(&format!("{path}.children[{i}]"), within)?;
        }
        Ok(())
    }

    /// The rules of this block itself; `true` when it has checked its children too
    /// (a layout checks its cells, which only it may hold).
    #[inline(never)]
    fn validate_own(&self, path: &str, within: Within) -> Result<bool> {
        if matches!(self.kind, BlockKind::Cell { .. }) != within.layout {
            let detail = if within.layout {
                format!(
                    "a layout holds only cells, not a {} block",
                    self.kind.type_name()
                )
            } else {
                "a cell belongs only in a layout".to_owned()
            };
            return Err(invalid(path, self.kind.type_name(), detail));
        }
        self.validate_form_block(path, within)?;
        self.validate_style(path)?;
        self.validate_run_colors(path)?;
        match &self.kind {
            BlockKind::Image {
                align,
                href,
                width,
                enlarge,
                ..
            } => {
                if *enlarge && href.is_some() {
                    return Err(invalid(
                        path,
                        "image",
                        "an image that enlarges on click links to its own full-size picture, \
                         so it can't have an href too"
                            .to_owned(),
                    ));
                }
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
            BlockKind::Gallery { columns, .. } => {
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
            BlockKind::More { text } => {
                self.validate_more(path, text.as_deref(), within.nested, within.in_form)?;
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
            BlockKind::Layout {
                gap,
                row_gap,
                justify,
                align,
                wrap: _,
                stack,
                width,
            } => {
                const W: &str = "layout";
                if within.layouts + 1 > LAYOUT_DEPTH_MAX {
                    return Err(invalid(
                        path,
                        W,
                        format!("layouts nest at most {LAYOUT_DEPTH_MAX} deep"),
                    ));
                }
                if !LAYOUT_CELLS_RANGE.contains(&self.children.len()) {
                    return Err(invalid(
                        path,
                        W,
                        format!(
                            "a layout holds {} to {} cells, not {}",
                            LAYOUT_CELLS_RANGE.start(),
                            LAYOUT_CELLS_RANGE.end(),
                            self.children.len()
                        ),
                    ));
                }
                if let Some(gap) = gap {
                    size(path, W, "gap", gap, SizeUse::Gap)?;
                }
                if let Some(row_gap) = row_gap {
                    size(path, W, "row_gap", row_gap, SizeUse::Gap)?;
                }
                if let Some(justify) = justify {
                    one_of(path, W, "justify", justify, &LAYOUT_JUSTIFY)?;
                }
                if let Some(align) = align {
                    one_of(path, W, "align", align, &LAYOUT_ALIGN)?;
                }
                if let Some(stack) = stack {
                    one_of(path, W, "stack", stack, &LAYOUT_STACK)?;
                }
                if let Some(width) = width {
                    one_of(path, W, "width", width, &LAYOUT_WIDTHS)?;
                }
                for (i, child) in self.children.iter().enumerate() {
                    child.validate(
                        &format!("{path}.children[{i}]"),
                        Within {
                            layout: true,
                            layouts: within.layouts + 1,
                            in_form: within.in_form,
                            nested: true,
                        },
                    )?;
                }
                return Ok(true);
            }
            BlockKind::Cell {
                size: track,
                size_medium,
                size_narrow,
                align,
            } => {
                const W: &str = "cell";
                for (field, value) in [
                    ("size", track),
                    ("size_medium", size_medium),
                    ("size_narrow", size_narrow),
                ] {
                    if let Some(value) = value {
                        size(path, W, field, value, SizeUse::Track)?;
                    }
                }
                if let Some(align) = align {
                    one_of(path, W, "align", align, &LAYOUT_ALIGN)?;
                }
            }
            BlockKind::Spacer { height } => {
                size(path, "spacer", "height", height, SizeUse::Height)?;
                if !self.children.is_empty() {
                    return Err(invalid(
                        path,
                        "spacer",
                        "a spacer holds no children".to_owned(),
                    ));
                }
            }
            BlockKind::Button {
                label,
                href,
                align,
                new_window: _,
            } => {
                const W: &str = "button";
                if label.trim().is_empty() {
                    return Err(invalid(path, W, "a button needs a label".to_owned()));
                }
                if href.is_empty() {
                    return Err(invalid(path, W, "a button needs a link".to_owned()));
                }
                if !crate::is_safe_href(href) {
                    return Err(invalid(path, W, format!("href {href:?} is not a safe link")));
                }
                if let Some(align) = align {
                    one_of(path, W, "align", align, &BUTTON_ALIGNMENTS)?;
                }
                if !self.children.is_empty() {
                    return Err(invalid(path, W, "a button holds no children".to_owned()));
                }
            }
            BlockKind::Paragraph {
                align, font_size, ..
            }
            | BlockKind::Heading {
                align, font_size, ..
            } => {
                let what = self.kind.type_name();
                if let Some(align) = align {
                    one_of(path, what, "align", align, &TEXT_ALIGNMENTS)?;
                }
                if let Some(size) = font_size.as_deref().filter(|s| !is_font_size_name(s)) {
                    return Err(invalid(
                        path,
                        what,
                        format!(
                            "font_size {size:?} is not a font size's name (lowercase letters and \
                             digits joined by single hyphens, at most {STYLE_NAME_MAX} bytes)"
                        ),
                    ));
                }
            }
            BlockKind::Quote { .. }
            | BlockKind::List { .. }
            | BlockKind::Code { .. }
            | BlockKind::Embed { .. }
            | BlockKind::Custom { .. }
            // Checked by `validate_form_block` above.
            | BlockKind::FormField { .. }
            | BlockKind::FormSubmit { .. }
            | BlockKind::FormEmbed { .. } => {}
        }
        Ok(false)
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
            enlarge: false,
        }
    }

    /// A layout with every option left to the theme (cells stack on narrow screens).
    pub fn layout() -> BlockKind {
        BlockKind::Layout {
            gap: None,
            row_gap: None,
            justify: None,
            align: None,
            wrap: false,
            stack: None,
            width: None,
        }
    }

    /// A cell taking an equal share of its layout's row.
    pub fn cell() -> BlockKind {
        BlockKind::Cell {
            size: None,
            size_medium: None,
            size_narrow: None,
            align: None,
        }
    }

    /// A button saying `label` that goes to `href`, with the theme's alignment, opening
    /// in the same window.
    pub fn button(label: impl Into<String>, href: impl Into<String>) -> BlockKind {
        BlockKind::Button {
            label: label.into(),
            href: href.into(),
            align: None,
            new_window: false,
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
            BlockKind::More { .. } => "more",
            BlockKind::Layout { .. } => "layout",
            BlockKind::Cell { .. } => "cell",
            BlockKind::Spacer { .. } => "spacer",
            BlockKind::Button { .. } => "button",
            BlockKind::Quote { .. } => "quote",
            BlockKind::List { .. } => "list",
            BlockKind::Code { .. } => "code",
            BlockKind::Embed { .. } => "embed",
            BlockKind::Custom { .. } => "custom",
            BlockKind::FormField { .. } => "form_field",
            BlockKind::FormSubmit { .. } => "form_submit",
            BlockKind::FormEmbed { .. } => "form_embed",
        }
    }
}
