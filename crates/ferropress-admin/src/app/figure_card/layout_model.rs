//! What the layout and spacer cards show, read from the block (plain functions,
//! tested without a browser): each cell's size and the flex share the preview
//! draws it with, a few lines summing up its content, the layout's own options as
//! its fields and selects show them, and the size fields' check as the author types.
//!
//! The edits themselves are `ferropress_editor_bridge::layout_edit`.

use ferropress_core::block::{Block, BlockKind, CssSize, SizeUse, Unit};
use ferropress_core::{LAYOUT_ALIGN, LAYOUT_STACK_DEFAULT};

/// How many of a cell's blocks the card lists before "and N more".
const PEEK_LINES: usize = 3;
/// The longest line of text the card shows of a block, in characters.
const PEEK_CHARS: usize = 80;

/// The justify choices: the block's value and the select's label. `""` is the
/// default (`start`).
pub(super) const JUSTIFY_CHOICES: [(&str, &str); 6] = [
    ("", "From the start"),
    ("center", "Centered"),
    ("end", "To the end"),
    ("space-between", "Space between"),
    ("space-around", "Space around"),
    ("space-evenly", "Space evenly"),
];

/// The layout's align choices; `""` is the default (`stretch`).
pub(super) const ALIGN_CHOICES: [(&str, &str); 4] = [
    ("", "Stretch to the row"),
    ("start", "Top"),
    ("center", "Center"),
    ("end", "Bottom"),
];

/// A cell's align choices; `""` follows the layout.
pub(super) const CELL_ALIGN_CHOICES: [(&str, &str); 5] = [
    ("", "The layout\u{2019}s"),
    ("start", "Top"),
    ("center", "Center"),
    ("end", "Bottom"),
    ("stretch", "Stretch"),
];

/// The stack choices; the default is [`LAYOUT_STACK_DEFAULT`].
pub(super) const STACK_CHOICES: [(&str, &str); 3] = [
    ("never", "Never"),
    ("medium", "On medium screens and below"),
    ("narrow", "On narrow screens"),
];

/// The layout's width choices; `""` is the text's own width.
pub(super) const WIDTH_CHOICES: [(&str, &str); 3] = [
    ("", "As wide as the text"),
    ("wide", "Wide"),
    ("full", "Full width"),
];

/// The quick picks under a cell's width: the value they set (`""` clears it to an
/// equal share) and their label.
pub(super) const SIZE_PICKS: [(&str, &str); 6] = [
    ("", "equal"),
    ("auto", "auto"),
    ("2fr", "2fr"),
    ("33.33%", "33.33%"),
    ("50%", "50%"),
    ("240px", "240px"),
];

/// The quick picks for a spacer's height.
pub(super) const HEIGHT_PICKS: [&str; 4] = ["1rem", "2rem", "4rem", "80px"];

/// The gap the preview draws when the layout leaves it to the theme.
const PREVIEW_GAP: &str = "1rem";

/// One line of a cell's summary: a short tag for the kind of block, and its text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PeekLine {
    pub kind: String,
    pub text: String,
    pub heading: bool,
}

/// One cell as the card draws it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CellView {
    pub uid: String,
    /// Its size on wide screens, as written (`""`: an equal share).
    pub size: String,
    pub size_medium: String,
    pub size_narrow: String,
    /// Its own alignment (`""`: the layout's).
    pub align: String,
    /// The theme style it wears, by name.
    pub theme_style: Option<String>,
    /// The tag on its top edge: its size, or `1fr` for an equal share.
    pub measure: String,
    /// The preview's `style`: its flex share and alignment.
    pub style: String,
    pub lines: Vec<PeekLine>,
    /// How many blocks the lines leave out.
    pub more: usize,
}

/// The layout's own options as its fields show them (`""`: unset).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct LayoutView {
    pub gap: String,
    pub row_gap: String,
    pub justify: String,
    pub align: String,
    pub wrap: bool,
    /// Always one of the stack choices (the default when unset).
    pub stack: String,
    pub width: String,
    /// The theme style it wears, by name.
    pub theme_style: Option<String>,
    pub cells: Vec<CellView>,
}

/// `block`'s layout fields, or `None` when it isn't a layout.
pub(super) fn layout_view(block: &Block) -> Option<LayoutView> {
    let BlockKind::Layout {
        gap,
        row_gap,
        justify,
        align,
        wrap,
        stack,
        width,
    } = &block.kind
    else {
        return None;
    };
    Some(LayoutView {
        gap: gap.clone().unwrap_or_default(),
        row_gap: row_gap.clone().unwrap_or_default(),
        justify: justify.clone().unwrap_or_default(),
        align: align.clone().unwrap_or_default(),
        wrap: *wrap,
        stack: stack
            .clone()
            .unwrap_or_else(|| LAYOUT_STACK_DEFAULT.to_owned()),
        width: width.clone().unwrap_or_default(),
        theme_style: block.style.clone(),
        cells: block.children.iter().filter_map(cell_view).collect(),
    })
}

fn cell_view(cell: &Block) -> Option<CellView> {
    let BlockKind::Cell {
        size,
        size_medium,
        size_narrow,
        align,
    } = &cell.kind
    else {
        return None;
    };
    let size = size.clone().unwrap_or_default();
    let align = align.clone().unwrap_or_default();
    let mut style = format!("--cell-flex:{}", preview_flex(&size));
    if let Some(a) = LAYOUT_ALIGN.iter().find(|a| **a == align) {
        style.push_str(&format!(";--cell-align:{}", flex_align(a)));
    }
    let lines: Vec<PeekLine> = cell.children.iter().take(PEEK_LINES).map(peek).collect();
    Some(CellView {
        uid: cell.uid.clone(),
        measure: if size.is_empty() {
            "1fr".to_owned()
        } else {
            size.clone()
        },
        size,
        size_medium: size_medium.clone().unwrap_or_default(),
        size_narrow: size_narrow.clone().unwrap_or_default(),
        align,
        theme_style: cell.style.clone(),
        style,
        more: cell.children.len().saturating_sub(lines.len()),
        lines,
    })
}

/// The preview's `flex` for a cell of `size`, as the public page's stylesheet
/// draws it (`ferropress-render`'s layout module): a share of the free space, a
/// fixed basis, or the content's own width. Built from the parsed size, so a
/// stored string never reaches the style; one that doesn't parse is an equal share.
pub(super) fn preview_flex(size: &str) -> String {
    match SizeUse::Track.parse(size) {
        Ok(CssSize::Auto) => "0 0 auto".to_owned(),
        Ok(CssSize::Value(n, Unit::Fr)) => format!("{n} 1 0%"),
        Ok(value @ CssSize::Value(..)) => format!("0 1 {value}"),
        Err(_) => "1 1 0%".to_owned(),
    }
}

/// The CSS `align-self` value for a layout alignment.
fn flex_align(align: &str) -> &'static str {
    match align {
        "start" => "flex-start",
        "center" => "center",
        "end" => "flex-end",
        _ => "stretch",
    }
}

/// The row's `style`: the layout's gap (the preview's when the theme's), and how
/// it spreads and aligns its cells.
pub(super) fn row_style(view: &LayoutView) -> String {
    let gap = SizeUse::Gap
        .parse(&view.gap)
        .map(|g| g.to_string())
        .unwrap_or_else(|_| PREVIEW_GAP.to_owned());
    let justify = match view.justify.as_str() {
        "center" => "center",
        "end" => "flex-end",
        "space-between" => "space-between",
        "space-around" => "space-around",
        "space-evenly" => "space-evenly",
        _ => "flex-start",
    };
    format!(
        "--ly-gap:{gap};--ly-justify:{justify};--ly-align:{}",
        flex_align(&view.align)
    )
}

/// The card's summary line: how many cells, and where they stack.
pub(super) fn summary(view: &LayoutView) -> String {
    let cells = match view.cells.len() {
        1 => "1 cell".to_owned(),
        n => format!("{n} cells"),
    };
    let stack = match view.stack.as_str() {
        "never" => "side by side on every screen",
        "medium" => "stacked on medium screens and below",
        _ => "stacked on narrow screens",
    };
    format!("{cells}, {stack}")
}

/// "Cell 2 of 3" for the cell `uid`; empty when it is gone.
pub(super) fn cell_label(view: &LayoutView, uid: &str) -> String {
    view.cells
        .iter()
        .position(|c| c.uid == uid)
        .map(|i| format!("Cell {} of {}", i + 1, view.cells.len()))
        .unwrap_or_default()
}

/// `(is first, is last)` for the cell `uid`.
pub(super) fn cell_ends(view: &LayoutView, uid: &str) -> (bool, bool) {
    let i = view.cells.iter().position(|c| c.uid == uid);
    (i == Some(0), i == Some(view.cells.len().saturating_sub(1)))
}

/// Why `text` can't be a size for `use_` (empty when it can, or is empty), for
/// the field's message while the author types.
pub(super) fn size_problem(use_: SizeUse, text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    use_.parse(text).err().unwrap_or_default()
}

/// A spacer's height, or `None` when it isn't a spacer.
pub(super) fn spacer_height(block: &Block) -> Option<String> {
    match &block.kind {
        BlockKind::Spacer { height } => Some(height.clone()),
        _ => None,
    }
}

/// The spacer preview's `style`, from the parsed height (a preview default when
/// it doesn't parse).
pub(super) fn spacer_style(height: &str) -> String {
    let h = SizeUse::Height
        .parse(height)
        .map(|h| h.to_string())
        .unwrap_or_else(|_| "2rem".to_owned());
    format!("--sp-h:{h}")
}

/// A block as one line of its cell's summary.
fn peek(block: &Block) -> PeekLine {
    let (kind, text) = match &block.kind {
        BlockKind::Heading { level, .. } => (format!("H{level}"), text_of(block)),
        BlockKind::Paragraph { .. } => ("\u{b6}".to_owned(), text_of(block)),
        BlockKind::Quote { .. } => ("\u{201c}".to_owned(), text_of(block)),
        BlockKind::List { ordered } => (
            if *ordered { "1." } else { "\u{2022}" }.to_owned(),
            text_of(block),
        ),
        BlockKind::Code { .. } => ("{ }".to_owned(), text_of(block)),
        BlockKind::Image { alt, caption, .. } => {
            let caption: String = caption.iter().map(|r| r.text.as_str()).collect();
            let text = [caption.trim(), alt.trim()]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or("Image")
                .to_owned();
            ("Img".to_owned(), text)
        }
        BlockKind::Gallery { .. } => ("\u{25a6}".to_owned(), count(block, "Gallery", "image")),
        BlockKind::Layout { .. } => ("\u{25a5}".to_owned(), count(block, "Layout", "cell")),
        BlockKind::Spacer { height } => ("\u{2195}".to_owned(), format!("Spacer, {height}")),
        BlockKind::Button { label, .. } => ("\u{25ad}".to_owned(), format!("Button, {label}")),
        BlockKind::Separator {} => ("\u{2014}".to_owned(), "Separator".to_owned()),
        BlockKind::More { .. } => ("\u{2702}".to_owned(), "Read more".to_owned()),
        BlockKind::Embed { provider, .. } => ("\u{2197}".to_owned(), format!("Embed, {provider}")),
        BlockKind::Custom { .. } => ("\u{2726}".to_owned(), "Plugin block".to_owned()),
        BlockKind::Cell { .. } => ("".to_owned(), "Cell".to_owned()),
        BlockKind::FormEmbed { .. } => ("\u{2709}".to_owned(), "Form".to_owned()),
        BlockKind::FormField { label, .. } => ("\u{2709}".to_owned(), format!("Field, {label}")),
        BlockKind::FormSubmit { label } => ("\u{2709}".to_owned(), format!("Button, {label}")),
    };
    PeekLine {
        heading: matches!(block.kind, BlockKind::Heading { .. }),
        kind,
        text: clip(&text),
    }
}

fn count(block: &Block, what: &str, item: &str) -> String {
    match block.children.len() {
        1 => format!("{what}, 1 {item}"),
        n => format!("{what}, {n} {item}s"),
    }
}

/// The block's text on one line (a list's or quote's first lines included).
fn text_of(block: &Block) -> String {
    let mut out = String::new();
    push_text(block, &mut out);
    let text = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        "(empty)".to_owned()
    } else {
        text
    }
}

fn push_text(block: &Block, out: &mut String) {
    match &block.kind {
        BlockKind::Paragraph { runs, .. }
        | BlockKind::Heading { runs, .. }
        | BlockKind::Quote { runs } => {
            for run in runs {
                out.push_str(&run.text);
            }
        }
        BlockKind::Code { source, .. } => out.push_str(source),
        _ => {}
    }
    for child in &block.children {
        if out.chars().count() >= PEEK_CHARS {
            return;
        }
        out.push(' ');
        push_text(child, out);
    }
}

/// `text` cut to [`PEEK_CHARS`], with an ellipsis when cut.
fn clip(text: &str) -> String {
    if text.chars().count() <= PEEK_CHARS {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(PEEK_CHARS - 1).collect();
    out.push('\u{2026}');
    out
}

#[cfg(test)]
#[path = "layout_model_tests.rs"]
mod tests;
