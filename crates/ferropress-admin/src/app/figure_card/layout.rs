//! The layout card (`design/revamp/layout-block.html`): the layout's row drawn to
//! scale, each cell at the flex share its size gives it on the page with a few
//! lines of what it holds, and an Add cell tile; under it, the selected cell's
//! panel ([`layout_cell`](super::layout_cell)) and, when opened, the layout's own
//! settings ([`layout_options`](super::layout_options)).
//!
//! A cell's blocks are written in a [cell editor](crate::app::cell_editor), as
//! the document's figures can't hold editable text of their own. Every edit is
//! one undo step in the editor this card is in.

use std::rc::Rc;

use ferropress_core::LAYOUT_CELLS_RANGE;
use ferropress_core::block::Block;
use ferropress_editor_bridge::layout_edit::{LayoutEdit, edit_layout};
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::layout_cell::cell_panel;
use super::layout_model::{CellView, LayoutView, layout_view, row_style, summary};
use super::layout_options::options_panel;
use super::{Nesting, current, try_apply};

/// A layout edit, as the card's parts make it: `Err` says why it wasn't kept.
pub(super) type Edit = Rc<dyn Fn(LayoutEdit) -> Result<(), String>>;

/// A cell's blocks now, by its uid.
pub(super) type Content = Rc<dyn Fn(&str) -> Vec<Block>>;

/// The layout's fields now, or none while it can't be read.
pub(super) fn view(ctx: &NodeViewCtx) -> LayoutView {
    current(ctx)
        .as_ref()
        .and_then(layout_view)
        .unwrap_or_default()
}

/// The layout card. `nesting` is where its editor sits: this layout is one
/// deeper.
#[component]
pub(super) fn layout_card(ctx: NodeViewCtx, nesting: Nesting) -> NodeHandle {
    let error = Signal::new(String::new());
    // The cell whose panel shows, by uid (a reorder keeps it).
    let selected_cell = Signal::new(Option::<String>::None);
    let settings = Signal::new(false);
    let edit: Edit = {
        let ctx = ctx.clone();
        Rc::new(move |e: LayoutEdit| try_apply(&ctx, |b| edit_layout(b, e)))
    };
    // A cell's blocks now, for its cell editor.
    let content_of: Content = {
        let ctx = ctx.clone();
        Rc::new(move |uid: &str| {
            current(&ctx)
                .and_then(|b| b.children.into_iter().find(|c| c.uid == uid))
                .map(|c| c.children)
                .unwrap_or_default()
        })
    };
    // A card-level action: its refusal shows under the card.
    let act = {
        let edit = edit.clone();
        move |e: LayoutEdit| match edit(e) {
            Ok(()) => error.set(String::new()),
            Err(why) => error.set(why),
        }
    };
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    // The layout's fields, read once per change for every part of the card.
    let lv = {
        let ctx = ctx.clone();
        Memo::new(move || view(&ctx))
    };
    let remover = ctx.clone();
    let options_edit = edit.clone();

    // A new cell goes after the selected one (else at the end), and is selected.
    let add_cell = {
        let ctx = ctx.clone();
        move || {
            let before: Vec<String> = view(&ctx).cells.into_iter().map(|c| c.uid).collect();
            act(LayoutEdit::AddCell {
                after: selected_cell.get().filter(|uid| before.contains(uid)),
            });
            let added = view(&ctx)
                .cells
                .into_iter()
                .find(|c| !before.contains(&c.uid));
            if let Some(cell) = added {
                selected_cell.set(Some(cell.uid));
            }
        }
    };
    let can_add = move || lv.get().cells.len() < *LAYOUT_CELLS_RANGE.end();
    // The selected cell, while it is still in the layout: a one-item list keyed
    // by it, so choosing another cell gives its panel fresh fields.
    let shown_cell = move || -> Vec<String> {
        selected_cell
            .get()
            .filter(|uid| lv.get().cells.iter().any(|c| &c.uid == uid))
            .into_iter()
            .collect()
    };

    rsx! {
        figure { class: "figcard lycard",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            div { class: "lycard__head",
                span { class: "lycard__title", "Layout" }
                span { class: "lycard__sum", {move || summary(&lv.get())} }
                span { class: "figcard__spacer" }
                button { class: "figcard__link", r#type: "button",
                    aria-expanded: {move || if settings.get() { "true" } else { "false" }},
                    onclick: move || settings.update(|open| *open = !*open),
                    "Layout settings" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()},
                    onclick: move || { remover.delete(); }, "Remove layout" }
            }
            div { class: "lycard__row",
                data-wrap: {move || if lv.get().wrap { "true" } else { "false" }},
                style: {move || row_style(&lv.get())},
                // Each cell sits in a slot taking its flex share and alignment,
                // keyed by everything it shows, so it redraws when it changes.
                for (style, cell) in lv.get().cells.into_iter().map(|c| (c.style.clone(), c)) {
                    div { key: format!("{cell:?}"), class: "lycard__slot", style: style.clone(),
                        {cell_tile(__scope, cell.clone(), selected_cell)}
                    }
                }
                button { class: "lycard__addcell", r#type: "button",
                    title: "Add a cell", aria-label: "Add a cell",
                    disabled: {move || read_only.get() || !can_add()},
                    onclick: add_cell, "+" }
            }
            for uid in shown_cell() {
                div { key: uid.clone(),
                    {cell_panel(__scope, read_only, lv, edit.clone(), uid.clone(), selected_cell, nesting, content_of.clone())}
                }
            }
            if settings.get() {
                {options_panel(__scope, read_only, lv, options_edit.clone(), nesting.cells.styles)}
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}

/// One cell of the row: its measure, a few lines of what it holds, and a press
/// that selects it.
#[component]
fn cell_tile(cell: CellView, selected_cell: Signal<Option<String>>) -> NodeHandle {
    let uid = cell.uid.clone();
    let is_selected = {
        let uid = uid.clone();
        Memo::new(move || selected_cell.get().as_deref() == Some(uid.as_str()))
    };
    let lines: Vec<NodeHandle> = cell
        .lines
        .iter()
        .map(|line| {
            let class = if line.heading {
                "lycard__line lycard__line--heading"
            } else {
                "lycard__line"
            };
            rsx! {
                span { class: class,
                    span { class: "lycard__kind", {line.kind.clone()} }
                    span { class: "lycard__text", {line.text.clone()} }
                }
            }
        })
        .collect();
    let more = match cell.more {
        0 => String::new(),
        1 => "and 1 more block".to_owned(),
        n => format!("and {n} more blocks"),
    };
    let empty = cell.lines.is_empty();
    let more_line = (!more.is_empty()).then(|| rsx! { span { class: "lycard__more", {more} } });
    let empty_line = empty.then(|| rsx! { span { class: "lycard__empty", "Empty" } });
    let measure = cell.measure;
    rsx! {
        button { class: "lycard__cell", r#type: "button",
            title: "Select this cell to size it or write in it",
            aria-pressed: {move || if is_selected.get() { "true" } else { "false" }},
            onclick: move || selected_cell.set(Some(uid.clone())),
            span { class: "lycard__size", {measure} }
            {empty_line}
            {lines}
            {more_line}
        }
    }
}
