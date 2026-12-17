//! The layout blocks' HTML: [`Layout`](BlockKind::Layout), [`Cell`](BlockKind::Cell)
//! and [`Spacer`](BlockKind::Spacer).
//!
//! ```html
//! <div class="fp-layout" data-stack="narrow" data-justify="center" data-align="center"
//!      data-wrap data-width="wide" style="--fp-gap:2rem;--fp-row-gap:1rem">
//!   <div class="fp-cell" data-size="33.33%" data-align="end"
//!        style="--fp-cell-flex:0 1 calc(33.33% - 0.6667 * var(--fp-gap))">…</div>
//!   <div class="fp-cell">…</div>
//! </div>
//! <div class="fp-spacer" aria-hidden="true" style="--fp-spacer-height:40px"></div>
//! ```
//!
//! **Content says what, the theme says how.** The enumerated options (`stack`,
//! `justify`, `align`, `wrap`, `width`) become `data-*` attributes, spelled from the fixed
//! lists in core, never from the stored string. The sizes become CSS custom
//! properties in a `style` attribute: the only CSS this module writes, and every
//! byte of it is generated here from a value parsed by [`SizeUse`] (a number and an
//! allow-listed unit), so a stored string can never reach the page. The theme's
//! stylesheet decides what the properties do (`docs/themes.md` has the reference
//! rules; the bundled minimal theme uses them).
//!
//! **Why flexbox terms.** Each cell's size travels with the cell, cells wrap when the
//! layout says so, and `auto` is the content's own width: that is what a flex row
//! does, and it is how WordPress draws its columns, so an imported page keeps its
//! proportions. A size becomes the cell's `flex` value:
//!
//! | size | `--fp-cell-flex` |
//! |---|---|
//! | `2fr` | `2 1 0%` (a share of the free space) |
//! | `33.33%` | `0 1 calc(33.33% - 0.6667 * var(--fp-gap))` (see below) |
//! | `240px` | `0 1 240px` |
//! | `auto` | `0 0 auto` |
//!
//! A percentage is of the row *less its gaps*: cells whose percentages add up to
//! 100 fill the row exactly, with the gaps between them, rather than overflowing
//! by the gaps' width. A cell of `p`% takes back `(1 - p/100)` of one gap; summed
//! over cells adding up to 100%, that is `n - 1` gaps, exactly the gaps there are.
//!
//! A stored tree that breaks the rules `BlockTree::validate` enforces on save still
//! renders without losing content: a value that doesn't parse is left to the theme,
//! a non-cell child of a layout gets a plain cell of its own, a cell outside a
//! layout is just its content, and an empty layout renders nothing.

use std::fmt::Write as _;

use ferropress_core::{
    Block, BlockKind, CssSize, LAYOUT_ALIGN, LAYOUT_JUSTIFY, LAYOUT_STACK, LAYOUT_STACK_DEFAULT,
    LAYOUT_WIDTHS, SizeUse, block::Unit,
};

use crate::blocks::{render_block, style_class};
use crate::{CustomBlockRenderer, RenderMode, Typography};

/// The entry of `allowed` equal to `value`: the fixed spelling, never the stored one.
fn listed(allowed: &'static [&'static str], value: Option<&str>) -> Option<&'static str> {
    let value = value?;
    allowed.iter().copied().find(|a| *a == value)
}

/// `value` parsed for `use_`, `None` if it doesn't parse.
fn parsed(use_: SizeUse, value: Option<&str>) -> Option<CssSize> {
    use_.parse(value?).ok()
}

/// A layout block (its children should all be cells).
pub(crate) fn layout(
    block: &Block,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
    typography: Typography,
) -> String {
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
        return String::new();
    };
    if block.children.is_empty() {
        return String::new();
    }
    let stack = listed(&LAYOUT_STACK, stack.as_deref()).unwrap_or(LAYOUT_STACK_DEFAULT);
    let mut open = format!(
        "<div class=\"fp-layout{}\" data-stack=\"{stack}\"",
        style_class(block)
    );
    if let Some(justify) = listed(&LAYOUT_JUSTIFY, justify.as_deref()) {
        let _ = write!(open, " data-justify=\"{justify}\"");
    }
    if let Some(align) = listed(&LAYOUT_ALIGN, align.as_deref()) {
        let _ = write!(open, " data-align=\"{align}\"");
    }
    if *wrap {
        open.push_str(" data-wrap");
    }
    if let Some(width) = listed(&LAYOUT_WIDTHS, width.as_deref()) {
        let _ = write!(open, " data-width=\"{width}\"");
    }
    let mut style = String::new();
    if let Some(gap) = parsed(SizeUse::Gap, gap.as_deref()) {
        let _ = write!(style, "--fp-gap:{gap};");
    }
    if let Some(row_gap) = parsed(SizeUse::Gap, row_gap.as_deref()) {
        let _ = write!(style, "--fp-row-gap:{row_gap};");
    }
    push_style(&mut open, &style);
    open.push('>');

    let mut out = open;
    for child in &block.children {
        match &child.kind {
            BlockKind::Cell { .. } => out.push_str(&cell(child, mode, custom, typography)),
            // Not a cell (refused on save): keep its content, in a plain cell.
            _ => {
                out.push_str("<div class=\"fp-cell\">");
                out.push_str(render_block(child, mode, custom, typography).as_str());
                out.push_str("</div>");
            }
        }
    }
    out.push_str("</div>");
    out
}

/// A cell, inside its layout.
fn cell(
    block: &Block,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
    typography: Typography,
) -> String {
    let BlockKind::Cell {
        size,
        size_medium,
        size_narrow,
        align,
    } = &block.kind
    else {
        return String::new();
    };
    let mut open = format!("<div class=\"fp-cell{}\"", style_class(block));
    let mut style = String::new();
    for (suffix, value) in [
        ("", size),
        ("-medium", size_medium),
        ("-narrow", size_narrow),
    ] {
        if let Some(size) = parsed(SizeUse::Track, value.as_deref()) {
            let _ = write!(open, " data-size{suffix}=\"{size}\"");
            let _ = write!(style, "--fp-cell-flex{suffix}:{};", flex(size));
        }
    }
    if let Some(align) = listed(&LAYOUT_ALIGN, align.as_deref()) {
        let _ = write!(open, " data-align=\"{align}\"");
    }
    push_style(&mut open, &style);
    open.push('>');
    let mut out = open;
    out.push_str(&content(block, mode, custom, typography));
    out.push_str("</div>");
    out
}

/// A cell's blocks, rendered in order (also how a cell outside a layout renders).
pub(crate) fn content(
    block: &Block,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
    typography: Typography,
) -> String {
    let mut out = String::new();
    for child in &block.children {
        out.push_str(render_block(child, mode, custom, typography).as_str());
    }
    out
}

/// A spacer: empty space of its height (the theme's default height if it has none
/// that parses).
pub(crate) fn spacer(height: &str) -> String {
    match SizeUse::Height.parse(height) {
        Ok(height) => format!(
            "<div class=\"fp-spacer\" aria-hidden=\"true\" style=\"--fp-spacer-height:{height}\"></div>"
        ),
        Err(_) => "<div class=\"fp-spacer\" aria-hidden=\"true\"></div>".to_owned(),
    }
}

/// Close `style` (a run of `--name:value;` declarations) into ` style="…"` on `open`,
/// dropping the last `;`. Nothing when there are none.
fn push_style(open: &mut String, style: &str) {
    if let Some(style) = style.strip_suffix(';') {
        let _ = write!(open, " style=\"{style}\"");
    }
}

/// The `flex` value standing for a cell `size` (see the module docs' table).
fn flex(size: CssSize) -> String {
    match size {
        CssSize::Auto => "0 0 auto".to_owned(),
        CssSize::Value(n, Unit::Fr) => format!("{n} 1 0%"),
        CssSize::Value(n, Unit::Percent) => {
            // (1 - p/100) in millionths: p is held in ten-thousandths, and
            // 100% is 1_000_000 of them.
            let back = 1_000_000_u64.saturating_sub(n.ten_thousandths());
            if back == 0 {
                format!("0 1 {n}%")
            } else {
                let digits = format!("{back:06}");
                let digits = digits.trim_end_matches('0');
                format!("0 1 calc({n}% - 0.{digits} * var(--fp-gap))")
            }
        }
        CssSize::Value(_, _) => format!("0 1 {size}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(s: &str) -> String {
        flex(SizeUse::Track.parse(s).unwrap())
    }

    #[test]
    fn sizes_become_flex_values() {
        assert_eq!(track("2fr"), "2 1 0%");
        assert_eq!(track("0.5fr"), "0.5 1 0%");
        assert_eq!(track("auto"), "0 0 auto");
        assert_eq!(track("240px"), "0 1 240px");
        assert_eq!(track("15rem"), "0 1 15rem");
        assert_eq!(track("100%"), "0 1 100%");
        assert_eq!(track("50%"), "0 1 calc(50% - 0.5 * var(--fp-gap))");
        assert_eq!(track("33.33%"), "0 1 calc(33.33% - 0.6667 * var(--fp-gap))");
        assert_eq!(
            track("66.6667%"),
            "0 1 calc(66.6667% - 0.333333 * var(--fp-gap))"
        );
    }
}
