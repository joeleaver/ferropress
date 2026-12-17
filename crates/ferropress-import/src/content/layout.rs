//! Layout blocks: `core/columns` and its `core/column`s, a horizontal `core/group`
//! (the editor's Row, a group with a flex layout) and `core/spacer` → Ferropress's
//! layout, cell and spacer blocks.
//!
//! Each column becomes a cell holding the column's blocks, its `width` the cell's
//! size; `verticalAlignment` becomes the layout's or the cell's `align`, and
//! `isStackedOnMobile: false` a layout that never stacks; a wide or full `align` is the
//! layout's `width`. A row's blocks each
//! become a cell, sized by their own flex setting (`auto` when they have none).
//! What still can't be represented flattens as before (`layout_flattened`): more
//! columns than a layout holds, layouts nested deeper than core allows. A setting
//! that can't be kept (a width outside the size grammar, a theme spacing preset)
//! drops alone (`layout_setting_dropped`) and the layout stays. Issues raised by a
//! column's content say which column they came from.

use ferropress_core::{
    Block, BlockKind, LAYOUT_CELLS_RANGE, LAYOUT_DEPTH_MAX, LAYOUT_WIDTHS, SizeUse,
};
use serde_json::Value;

use super::gutenberg::{GBlock, Inner};
use super::{Converter, block, block_with};
use crate::report::{Issue, Level};

/// What a layout's location adds to the issues raised inside it; only the
/// innermost layout's is added.
const IN_LAYOUT: &str = " (in a layout: ";

/// WordPress's spacer height when the block doesn't save one.
const SPACER_DEFAULT_HEIGHT: &str = "100px";

/// A layout's own settings, before its cells.
#[derive(Default)]
pub(super) struct Settings {
    pub(super) gap: Option<String>,
    pub(super) row_gap: Option<String>,
    pub(super) justify: Option<String>,
    pub(super) align: Option<String>,
    pub(super) wrap: bool,
    pub(super) stack: Option<String>,
    pub(super) width: Option<String>,
}

impl Settings {
    pub(super) fn into_kind(self) -> BlockKind {
        BlockKind::Layout {
            gap: self.gap,
            row_gap: self.row_gap,
            justify: self.justify,
            align: self.align,
            wrap: self.wrap,
            stack: self.stack,
            width: self.width,
        }
    }
}

impl Converter<'_, '_> {
    /// `core/columns`: a layout with a cell per column.
    pub(crate) fn columns_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let columns: Vec<&GBlock> = b.blocks().collect();
        let why = if columns.iter().any(|c| c.name != "core/column") {
            Some("it holds blocks other than columns".to_owned())
        } else {
            self.cannot_lay_out(columns.len(), "columns")
        };
        if let Some(why) = why {
            return self.flatten(b, &why, out);
        }
        let mut settings = Settings {
            align: vertical_alignment(b).map(str::to_owned),
            width: self.layout_width(b),
            ..Settings::default()
        };
        self.gaps(b, &mut settings);
        if b.attrs.get("isStackedOnMobile") == Some(&Value::Bool(false)) {
            settings.stack = Some("never".to_owned());
        }
        let n = columns.len();
        let mut cells = Vec::with_capacity(n);
        for (k, column) in columns.into_iter().enumerate() {
            let size = self.column_width(column);
            let align = vertical_alignment(column);
            let content = self.under_block(column, |conv| {
                conv.inside(&format!("column {} of {n}", k + 1), |conv| {
                    let mut content = Vec::new();
                    conv.walk_pieces(column, &mut content);
                    content
                })
            });
            let mut cell = cell(size, align, content);
            cell.style = self.block_style(column, "cell");
            cells.push(cell);
        }
        let mut layout = block_with(settings.into_kind(), cells);
        layout.style = self.block_style(b, "layout");
        out.push(layout);
    }

    /// A group with a horizontal flex layout (the editor's Row): a layout with a
    /// cell per block, the blocks side by side and wrapping, as WordPress shows them.
    pub(crate) fn row_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let items: Vec<&GBlock> = b.blocks().collect();
        if let Some(why) = self.cannot_lay_out(items.len(), "blocks") {
            return self.flatten(b, &why, out);
        }
        let layout = b.attrs.get("layout");
        let setting = |key: &str| layout.and_then(|l| l.get(key)).and_then(Value::as_str);
        let mut settings = Settings {
            justify: setting("justifyContent")
                .and_then(|j| match j {
                    "left" => Some("start"),
                    "center" => Some("center"),
                    "right" => Some("end"),
                    "space-between" => Some("space-between"),
                    _ => None,
                })
                .map(str::to_owned),
            // A row centres its blocks across unless told otherwise.
            align: Some(
                match setting("verticalAlignment") {
                    Some("top") => "start",
                    Some("bottom") => "end",
                    Some("stretch") => "stretch",
                    _ => "center",
                }
                .to_owned(),
            ),
            wrap: setting("flexWrap") != Some("nowrap"),
            stack: Some("never".to_owned()),
            width: self.layout_width(b),
            ..Settings::default()
        };
        self.gaps(b, &mut settings);
        let n = items.len();
        let mut cells = Vec::with_capacity(n);
        for (k, item) in items.into_iter().enumerate() {
            let place = format!("block {} of {n} in a row", k + 1);
            if item.name == "core/spacer" {
                // Space along the row: an empty cell as wide as the spacer.
                if let Some(width) = self.row_spacer_width(item) {
                    cells.push(cell(Some(width), None, Vec::new()));
                }
                continue;
            }
            let size = self.item_size(item);
            let content = self.inside(&place, |conv| {
                let mut content = Vec::new();
                conv.map_block(item, &mut content);
                content
            });
            if !content.is_empty() {
                cells.push(cell(Some(size), None, content));
            }
        }
        if cells.is_empty() {
            self.look_not_kept(b, "layout");
        } else {
            let mut layout = block_with(settings.into_kind(), cells);
            layout.style = self.block_style(b, "layout");
            out.push(layout);
        }
    }

    /// A stacked group whose look maps to a style the theme declares for a layout (a
    /// card, say): a layout of one cell holding the group's blocks, wearing the style.
    /// `false`, and nothing done, when its look maps to none (or it can't be a layout
    /// here): the group then flattens as any container does.
    pub(crate) fn styled_group(&mut self, b: &GBlock, out: &mut Vec<Block>) -> bool {
        let signals = super::Signals::of_block(b);
        if super::container_style(self.ctx.styles, "layout", &signals).is_none()
            || self.cannot_lay_out(1, "blocks").is_some()
        {
            return false;
        }
        let settings = Settings {
            width: self.layout_width(b),
            ..Settings::default()
        };
        let content = self.inside("a group", |conv| {
            let mut content = Vec::new();
            conv.walk_pieces(b, &mut content);
            content
        });
        let mut layout = block_with(settings.into_kind(), vec![cell(None, None, content)]);
        // The same style, now that a layout wears it, with whatever of the look it
        // doesn't keep (a block style the theme lacks) reported.
        layout.style = self.block_style(b, "layout");
        out.push(layout);
        true
    }

    /// `core/spacer`: empty space of the height it saved (WordPress's 100px when it
    /// saved none).
    pub(crate) fn spacer_block(&mut self, b: &GBlock) -> Option<Block> {
        let raw = match b.attrs.get("height") {
            Some(Value::Number(n)) => format!("{n}px"),
            Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_owned(),
            _ if b.attrs.get("width").is_some() => {
                self.issue(
                    Issue::new(
                        Level::Note,
                        "layout_flattened",
                        "a horizontal spacer outside a row was removed (Ferropress's spacer is \
                         vertical space)",
                    )
                    .with_detail(b.opener()),
                );
                return None;
            }
            _ => SPACER_DEFAULT_HEIGHT.to_owned(),
        };
        match size(&raw, SizeUse::Height) {
            Ok(height) => Some(block(BlockKind::Spacer { height })),
            Err(why) => {
                self.setting_dropped(b, format!("a spacer {raw:?} tall was removed: {why}"));
                None
            }
        }
    }

    /// Why `n` blocks can't become a layout here, if they can't.
    pub(super) fn cannot_lay_out(&self, n: usize, what: &str) -> Option<String> {
        if n == 0 {
            Some(format!("it holds no {what}"))
        } else if !LAYOUT_CELLS_RANGE.contains(&n) {
            Some(format!(
                "it has {n} {what}, and a layout holds at most {}",
                LAYOUT_CELLS_RANGE.end()
            ))
        } else if self.layouts >= LAYOUT_DEPTH_MAX {
            Some(format!(
                "layouts nest at most {LAYOUT_DEPTH_MAX} deep, and this one is deeper"
            ))
        } else {
            None
        }
    }

    /// Keep a layout block's content but not its arrangement.
    pub(super) fn flatten(&mut self, b: &GBlock, why: &str, out: &mut Vec<Block>) {
        self.issue(
            Issue::new(
                Level::Note,
                "layout_flattened",
                format!(
                    "a {} block's layout was not kept ({why}); its content follows in order",
                    b.name.trim_start_matches("core/")
                ),
            )
            .with_detail(b.opener()),
        );
        // Its look goes with its layout: nothing is left to wear it.
        self.look_not_kept(b, "layout");
        // A flattened columns block's columns are part of what this note says:
        // their content follows without a note each, but a column's look is lost.
        for piece in &b.inner {
            match piece {
                Inner::Block(column) if column.name == "core/column" => {
                    self.look_not_kept(column, "cell");
                    self.under_block(column, |conv| conv.walk_pieces(column, out));
                }
                Inner::Block(other) => self.map_block(other, out),
                Inner::Html(_) => self.walk_html(piece, out),
            }
        }
    }

    /// Run `f` one layout deeper, adding `place` to the issues it raises (those
    /// a deeper layout hasn't already placed).
    pub(super) fn inside(
        &mut self,
        place: &str,
        f: impl FnOnce(&mut Self) -> Vec<Block>,
    ) -> Vec<Block> {
        let from = self.issues.len();
        self.layouts += 1;
        let content = f(self);
        self.layouts -= 1;
        for issue in &mut self.issues[from..] {
            if !issue.message.contains(IN_LAYOUT) {
                issue.message = format!("{}{IN_LAYOUT}{place})", issue.message);
            }
        }
        content
    }

    /// The width past the text column a block's `align` gives its layout. Only a layout in
    /// the text itself has one: inside another, WordPress keeps it to its column.
    pub(super) fn layout_width(&self, b: &GBlock) -> Option<String> {
        b.attr_str("align")
            .filter(|a| self.layouts == 0 && LAYOUT_WIDTHS.contains(a))
            .map(str::to_owned)
    }

    /// The `blockGap` spacing setting: one gap, or `left` across and `top` between rows.
    fn gaps(&mut self, b: &GBlock, settings: &mut Settings) {
        let Some(gap) = b
            .attrs
            .get("style")
            .and_then(|s| s.get("spacing"))
            .and_then(|s| s.get("blockGap"))
        else {
            return;
        };
        let (across, rows) = match gap {
            Value::Object(sides) => (sides.get("left"), sides.get("top")),
            other => (Some(other), None),
        };
        settings.gap = across.and_then(|v| self.gap(b, v));
        settings.row_gap = rows.and_then(|v| self.gap(b, v));
    }

    fn gap(&mut self, b: &GBlock, v: &Value) -> Option<String> {
        let raw = v.as_str()?.trim();
        let kept = if raw.starts_with("var:") {
            Err("it is a theme spacing preset, which Ferropress can't resolve".to_owned())
        } else {
            size(raw, SizeUse::Gap)
        };
        kept.map_err(|why| {
            self.setting_dropped(
                b,
                format!("a layout's gap {raw:?} was not kept ({why}); the theme's gap is used"),
            )
        })
        .ok()
    }

    /// A column's `width`: a string with its unit, or (from older editors) a number
    /// that is a percentage. `None`: an equal share.
    fn column_width(&mut self, column: &GBlock) -> Option<String> {
        let raw = match column.attrs.get("width")? {
            Value::Number(n) => format!("{n}%"),
            Value::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
            _ => return None,
        };
        size(&raw, SizeUse::Track)
            .map_err(|why| {
                self.setting_dropped(
                    column,
                    format!(
                        "a column's width {raw:?} was not kept ({why}); it takes an equal share"
                    ),
                )
            })
            .ok()
    }

    /// A row block's own flex size: `fill` grows, `fixed` keeps its `flexSize`,
    /// anything else is as wide as its content.
    fn item_size(&mut self, item: &GBlock) -> String {
        let flex = item.attrs.get("style").and_then(|s| s.get("layout"));
        let get = |key: &str| flex.and_then(|f| f.get(key)).and_then(Value::as_str);
        match (get("selfStretch"), get("flexSize")) {
            (Some("fill"), _) => "1fr".to_owned(),
            (Some("fixed"), Some(raw)) => size(raw, SizeUse::Track).unwrap_or_else(|why| {
                self.setting_dropped(
                    item,
                    format!("a block's size in a row {raw:?} was not kept ({why}); it is as wide as its content"),
                );
                "auto".to_owned()
            }),
            _ => "auto".to_owned(),
        }
    }

    /// A spacer in a row is space along it: `1fr` when it fills the row, its
    /// fixed `flexSize` when it has one that fits (as WordPress, which sets a
    /// flex basis only then), else its `width`, if it has one that fits. A spacer
    /// with none of these is removed, and the report says so.
    fn row_spacer_width(&mut self, spacer: &GBlock) -> Option<String> {
        let flex = spacer.attrs.get("style").and_then(|s| s.get("layout"));
        let get = |key: &str| flex.and_then(|f| f.get(key)).and_then(Value::as_str);
        match (get("selfStretch"), get("flexSize")) {
            (Some("fill"), _) => return Some("1fr".to_owned()),
            (Some("fixed"), Some(raw)) => match size(raw, SizeUse::Track) {
                Ok(fixed) => return Some(fixed),
                Err(why) => self.setting_dropped(
                    spacer,
                    format!(
                        "a spacer's size in a row {raw:?} was not kept ({why}); its width is used"
                    ),
                ),
            },
            _ => {}
        }
        let raw = match spacer.attrs.get("width") {
            Some(Value::Number(n)) => format!("{n}px"),
            Some(Value::String(s)) => s.trim().to_owned(),
            _ => {
                self.setting_dropped(
                    spacer,
                    "a spacer in a row with no width was removed".to_owned(),
                );
                return None;
            }
        };
        size(&raw, SizeUse::Track)
            .map_err(|why| {
                self.setting_dropped(
                    spacer,
                    format!("a spacer {raw:?} wide in a row was removed: {why}"),
                )
            })
            .ok()
    }

    pub(super) fn setting_dropped(&mut self, b: &GBlock, message: String) {
        self.issue(
            Issue::new(Level::Note, "layout_setting_dropped", message).with_detail(b.opener()),
        );
    }
}

/// A cell holding `content`.
pub(super) fn cell(
    size: Option<String>,
    align: Option<&'static str>,
    content: Vec<Block>,
) -> Block {
    block_with(
        BlockKind::Cell {
            size,
            size_medium: None,
            size_narrow: None,
            align: align.map(str::to_owned),
        },
        content,
    )
}

/// A block's `verticalAlignment` as a layout or cell `align`.
pub(super) fn vertical_alignment(b: &GBlock) -> Option<&'static str> {
    match b.attr_str("verticalAlignment")? {
        "top" => Some("start"),
        "center" => Some("center"),
        "bottom" => Some("end"),
        "stretch" => Some("stretch"),
        _ => None,
    }
}

/// `raw` as a size for `use_`, its number rounded to the grammar's four decimal
/// places first (older editors saved widths like `33.333333333%`). The result is
/// the normalised form core stores.
pub(super) fn size(raw: &str, use_: SizeUse) -> Result<String, String> {
    let lower = raw.trim().to_ascii_lowercase();
    let split = lower
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(lower.len());
    let (number, unit) = lower.split_at(split);
    let rounded = match number.parse::<f64>() {
        Ok(n) if number.contains('.') => {
            let fixed = format!("{n:.4}");
            fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
        _ => number.to_owned(),
    };
    use_.parse(&format!("{rounded}{unit}"))
        .map(|s| s.to_string())
}
