//! Edits the admin's layout and spacer cards make to the blocks a
//! [`Figures`](crate::Figures) store holds: a new layout from a preset, a new
//! spacer, and each change to a layout's cells and options, checked against the
//! rules `BlockTree::validate` enforces on save so the card refuses what a save
//! would refuse, at the field the author is typing in.
//!
//! Each edit takes the block as it is held and returns an edited copy (the card
//! holds it under a new key: one undo step), or why the input can't be kept. A
//! cell is named by its uid, which a reorder doesn't change, so an edit aimed at
//! a cell still finds it after the cells have moved.
//!
//! Sizes are kept in their normalised spelling (`SizeUse::parse`'s `Display`):
//! `33.330%` is kept as `33.33%`, and a bare `0` gap as `0px`.

use ferropress_core::block::{Block, BlockKind, BlockTree};
use ferropress_core::{
    LAYOUT_ALIGN, LAYOUT_CELLS_RANGE, LAYOUT_DEPTH_MAX, LAYOUT_JUSTIFY, LAYOUT_STACK,
    LAYOUT_STACK_DEFAULT, LAYOUT_WIDTHS, SizeUse,
};

use crate::from_doc::new_block;
use crate::style_edit::checked_style;

/// A spacer's height when it is inserted: about two lines of text.
pub const SPACER_HEIGHT_DEFAULT: &str = "2rem";

/// The layouts the editor's "+" menu offers: starting points only, as every size
/// stays editable on the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Two equal cells.
    Halves,
    /// Three equal cells.
    Thirds,
    /// A third, then two thirds.
    ThirdTwoThirds,
    /// Two thirds, then a third.
    TwoThirdsThird,
    /// Four equal cells.
    Quarters,
}

impl Preset {
    /// Every preset, in the menu's order.
    pub const ALL: [Preset; 5] = [
        Preset::Halves,
        Preset::Thirds,
        Preset::ThirdTwoThirds,
        Preset::TwoThirdsThird,
        Preset::Quarters,
    ];

    /// The preset's name in the menu.
    pub fn label(self) -> &'static str {
        match self {
            Preset::Halves => "2 equal",
            Preset::Thirds => "3 equal",
            Preset::ThirdTwoThirds => "\u{2153} + \u{2154}",
            Preset::TwoThirdsThird => "\u{2154} + \u{2153}",
            Preset::Quarters => "4 equal",
        }
    }

    /// Each cell's size: `None` is an equal share (`1fr`, left to the default).
    pub fn sizes(self) -> &'static [Option<&'static str>] {
        match self {
            Preset::Halves => &[None, None],
            Preset::Thirds => &[None, None, None],
            Preset::ThirdTwoThirds => &[None, Some("2fr")],
            Preset::TwoThirdsThird => &[Some("2fr"), None],
            Preset::Quarters => &[None, None, None, None],
        }
    }
}

/// A new layout shaped like `preset`: empty cells, every option the theme's.
pub fn layout_of(preset: Preset) -> Block {
    let cells = preset
        .sizes()
        .iter()
        .map(|size| {
            new_block(
                BlockKind::Cell {
                    size: size.map(str::to_owned),
                    size_medium: None,
                    size_narrow: None,
                    align: None,
                },
                Vec::new(),
            )
        })
        .collect();
    new_block(BlockKind::layout(), cells)
}

/// A new spacer [`SPACER_HEIGHT_DEFAULT`] tall.
pub fn spacer() -> Block {
    new_block(
        BlockKind::Spacer {
            height: SPACER_HEIGHT_DEFAULT.to_owned(),
        },
        Vec::new(),
    )
}

/// How deep the layouts in `blocks` nest: 0 with none, 1 for a layout with no
/// layout in its cells, and so on.
pub fn layout_depth(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|b| {
            let inner = layout_depth(&b.children);
            match b.kind {
                BlockKind::Layout { .. } => inner + 1,
                _ => inner,
            }
        })
        .max()
        .unwrap_or(0)
}

/// Whether `blocks` may go in a cell of a layout that sits `depth` deep (1 for a
/// layout in the document itself): their own layouts may nest only as far as
/// [`LAYOUT_DEPTH_MAX`] leaves room for. `Err` says so in the author's terms.
pub fn fits_in_cell(depth: usize, blocks: &[Block]) -> Result<(), String> {
    if depth + layout_depth(blocks) > LAYOUT_DEPTH_MAX {
        return Err(format!(
            "Layouts can sit at most {LAYOUT_DEPTH_MAX} deep, one inside another; \
             this cell is already {depth} deep, so it can't hold that layout."
        ));
    }
    Ok(())
}

/// A cell's content as the cell editor gives it back: an editor holding nothing
/// (one empty paragraph, as every empty document is) is an empty cell.
pub fn cell_content(blocks: Vec<Block>) -> Vec<Block> {
    match blocks.as_slice() {
        [only] if is_empty_paragraph(only) => Vec::new(),
        _ => blocks,
    }
}

fn is_empty_paragraph(block: &Block) -> bool {
    matches!(&block.kind, BlockKind::Paragraph { runs, .. } if runs.iter().all(|r| r.text.is_empty()))
        && block.children.is_empty()
}

/// Which of a cell's three sizes: the one it has on wide screens, and its
/// overrides at the `medium` and `narrow` breakpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Breakpoint {
    Wide,
    Medium,
    Narrow,
}

/// One change to a layout, as the author typed or chose it.
#[derive(Clone, Debug, PartialEq)]
pub enum LayoutEdit {
    /// A new empty cell (an equal share) after the cell with this uid; `None`:
    /// at the end.
    AddCell {
        after: Option<String>,
    },
    /// Take out the cell with this uid, and its content. The last cell stays.
    RemoveCell(String),
    /// Move the cell one place earlier (`-1`) or later (`1`).
    MoveCell(String, isize),
    /// A cell's size at a breakpoint, in [`SizeUse::Track`]'s grammar; empty
    /// clears it (an equal share on wide screens, the wider size below).
    CellSize(String, Breakpoint, String),
    /// A cell's alignment across the row: one of [`LAYOUT_ALIGN`], or `None` for
    /// the layout's.
    CellAlign(String, Option<String>),
    /// A cell's block style, one of the theme's by name; `None` (or empty) for none
    /// ([`crate::style_edit`]).
    CellStyle(String, Option<String>),
    /// The layout's own block style, as [`LayoutEdit::CellStyle`].
    Style(Option<String>),
    /// A cell's content: the blocks the cell editor gave back, for a layout that
    /// sits `depth` deep (1 for a layout in the document itself), so the blocks'
    /// own layouts are checked against [`LAYOUT_DEPTH_MAX`] ([`fits_in_cell`]).
    CellContent {
        uid: String,
        blocks: Vec<Block>,
        depth: usize,
    },
    /// The gap between cells ([`SizeUse::Gap`]); empty is the theme's.
    Gap(String),
    /// The gap between rows ([`SizeUse::Gap`]); empty is the same as the gap.
    RowGap(String),
    /// One of [`LAYOUT_JUSTIFY`], or `None` for the default (`start`).
    Justify(Option<String>),
    /// One of [`LAYOUT_ALIGN`], or `None` for the default (`stretch`).
    Align(Option<String>),
    Wrap(bool),
    /// One of [`LAYOUT_STACK`]; the default ([`LAYOUT_STACK_DEFAULT`]) is kept
    /// as unset.
    Stack(String),
    /// One of [`LAYOUT_WIDTHS`], or `None` for the text's own width.
    Width(Option<String>),
}

/// `block` (a layout) with `edit` made; `Err` says why it can't be kept.
pub fn edit_layout(block: &Block, edit: LayoutEdit) -> Result<Block, String> {
    let mut block = block.clone();
    let BlockKind::Layout {
        gap,
        row_gap,
        justify,
        align,
        wrap,
        stack,
        width,
    } = &mut block.kind
    else {
        return Err("this figure isn't a layout".to_owned());
    };
    match edit {
        LayoutEdit::Gap(text) => *gap = parse_size(SizeUse::Gap, "gap", &text)?,
        LayoutEdit::RowGap(text) => *row_gap = parse_size(SizeUse::Gap, "row gap", &text)?,
        LayoutEdit::Justify(choice) => *justify = listed(&LAYOUT_JUSTIFY, choice, "justify")?,
        LayoutEdit::Align(choice) => *align = listed(&LAYOUT_ALIGN, choice, "alignment")?,
        LayoutEdit::Wrap(on) => *wrap = on,
        LayoutEdit::Stack(choice) => {
            *stack = listed(&LAYOUT_STACK, Some(choice), "stacking")?
                .filter(|s| s != LAYOUT_STACK_DEFAULT);
        }
        LayoutEdit::Width(choice) => *width = listed(&LAYOUT_WIDTHS, choice, "width")?,
        LayoutEdit::AddCell { after } => add_cell(&mut block.children, after.as_deref())?,
        LayoutEdit::RemoveCell(uid) => {
            let i = cell_index(&block.children, &uid)?;
            if block.children.len() <= *LAYOUT_CELLS_RANGE.start() {
                return Err(
                    "A layout keeps at least one cell; remove the layout to take it out."
                        .to_owned(),
                );
            }
            block.children.remove(i);
        }
        LayoutEdit::MoveCell(uid, by) => {
            let i = cell_index(&block.children, &uid)?;
            let to = i
                .checked_add_signed(by)
                .filter(|to| *to < block.children.len())
                .ok_or_else(|| "That cell can't move further that way.".to_owned())?;
            let cell = block.children.remove(i);
            block.children.insert(to, cell);
        }
        LayoutEdit::CellSize(uid, at, text) => {
            let i = cell_index(&block.children, &uid)?;
            let parsed = parse_size(SizeUse::Track, "size", &text)?;
            if let BlockKind::Cell {
                size,
                size_medium,
                size_narrow,
                ..
            } = &mut block.children[i].kind
            {
                *match at {
                    Breakpoint::Wide => size,
                    Breakpoint::Medium => size_medium,
                    Breakpoint::Narrow => size_narrow,
                } = parsed;
            }
        }
        LayoutEdit::CellAlign(uid, choice) => {
            let i = cell_index(&block.children, &uid)?;
            let choice = listed(&LAYOUT_ALIGN, choice, "alignment")?;
            if let BlockKind::Cell { align, .. } = &mut block.children[i].kind {
                *align = choice;
            }
        }
        LayoutEdit::CellStyle(uid, style) => {
            let i = cell_index(&block.children, &uid)?;
            block.children[i].style = checked_style("cell", style.as_deref())?;
        }
        LayoutEdit::Style(style) => block.style = checked_style("layout", style.as_deref())?,
        LayoutEdit::CellContent { uid, blocks, depth } => {
            let i = cell_index(&block.children, &uid)?;
            fits_in_cell(depth, &blocks)?;
            if blocks
                .iter()
                .any(|b| matches!(b.kind, BlockKind::Cell { .. }))
            {
                return Err("A cell can't hold a cell of its own.".to_owned());
            }
            BlockTree::from_blocks(blocks.clone())
                .validate()
                .map_err(|e| format!("The cell's content can't be kept: {e}"))?;
            block.children[i].children = blocks;
        }
    }
    Ok(block)
}

/// `block` (a spacer) with its height set from `text` ([`SizeUse::Height`]).
pub fn edit_spacer(block: &Block, text: &str) -> Result<Block, String> {
    let mut block = block.clone();
    let BlockKind::Spacer { height } = &mut block.kind else {
        return Err("this figure isn't a spacer".to_owned());
    };
    *height = parse_size(SizeUse::Height, "height", text)?
        .ok_or_else(|| "A spacer needs a height, such as 2rem or 40px.".to_owned())?;
    Ok(block)
}

/// `text` as a size for `use_`, normalised; empty is `None`. The error names
/// `what` and says what the grammar allows.
pub fn parse_size(use_: SizeUse, what: &str, text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    use_.parse(text)
        .map(|size| Some(size.to_string()))
        .map_err(|why| format!("The {what} can't be {text:?}: {why}."))
}

/// `choice` if it is one of `allowed`, in the list's own spelling.
fn listed(
    allowed: &[&'static str],
    choice: Option<String>,
    what: &str,
) -> Result<Option<String>, String> {
    match choice {
        None => Ok(None),
        Some(c) if c.is_empty() => Ok(None),
        Some(c) => allowed
            .iter()
            .find(|a| **a == c)
            .map(|a| Some((*a).to_owned()))
            .ok_or_else(|| format!("{c:?} isn't a {what} a layout can have.")),
    }
}

fn cell_index(cells: &[Block], uid: &str) -> Result<usize, String> {
    cells
        .iter()
        .position(|c| c.uid == uid)
        .ok_or_else(|| "That cell is no longer in the layout.".to_owned())
}

fn add_cell(cells: &mut Vec<Block>, after: Option<&str>) -> Result<(), String> {
    if cells.len() >= *LAYOUT_CELLS_RANGE.end() {
        return Err(format!(
            "A layout holds at most {} cells.",
            LAYOUT_CELLS_RANGE.end()
        ));
    }
    let at = match after {
        Some(uid) => cell_index(cells, uid)? + 1,
        None => cells.len(),
    };
    cells.insert(at, new_block(BlockKind::cell(), Vec::new()));
    Ok(())
}
