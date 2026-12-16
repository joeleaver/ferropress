//! The selected cell's panel, under the layout card's row: where the cell sits
//! ("Cell 2 of 3"), Move left / Move right, Edit content (its blocks, in a
//! [cell editor](crate::app::cell_editor)) and Remove cell; then its width with
//! quick picks, its widths on medium and narrow screens, and its alignment.
//!
//! A layout keeps at least one cell, so Remove cell is off for the last one:
//! taking the layout out is Remove layout's job, a choice the author makes on
//! purpose rather than a side effect of emptying it (as a gallery keeps its last
//! image).

use std::rc::Rc;

use ferropress_core::SizeUse;
use ferropress_core::block::Block;
use ferropress_editor_bridge::layout_edit::{Breakpoint, LayoutEdit};
use rinch::prelude::*;

use super::Nesting;
use super::layout::{Content, Edit};
use super::layout_model::{
    CELL_ALIGN_CHOICES, CellView, LayoutView, SIZE_PICKS, cell_ends, cell_label,
};
use super::layout_options::{SizeField, size_field};
use super::style_menu::{Placing, SetStyle, style_menu};
use crate::app::cell_editor::CellRequest;

/// The panel for the cell `uid` of the layout `lv` shows. `selected_cell` is the
/// card's selection, moved off a removed cell; `nesting` is where the card's
/// editor sits; `content_of` reads a cell's blocks for its cell editor.
#[component]
#[allow(clippy::too_many_arguments)]
pub(super) fn cell_panel(
    read_only: Memo<bool>,
    lv: Memo<LayoutView>,
    edit: Edit,
    uid: String,
    selected_cell: Signal<Option<String>>,
    nesting: Nesting,
    content_of: Content,
) -> NodeHandle {
    let error = Signal::new(String::new());
    let send = {
        let edit = edit.clone();
        move |e: LayoutEdit| match edit(e) {
            Ok(()) => error.set(String::new()),
            Err(why) => error.set(why),
        }
    };
    // This cell's fields, its heading and whether it is first or last.
    let cell = {
        let uid = uid.clone();
        Memo::new(move || lv.get().cells.into_iter().find(|c| c.uid == uid))
    };
    let label = {
        let uid = uid.clone();
        Memo::new(move || cell_label(&lv.get(), &uid))
    };
    let ends = {
        let uid = uid.clone();
        Memo::new(move || cell_ends(&lv.get(), &uid))
    };
    let field =
        move |pick: fn(&CellView) -> String| cell.get().as_ref().map(pick).unwrap_or_default();

    let move_by = |by: isize| {
        let (send, uid) = (send.clone(), uid.clone());
        move || send(LayoutEdit::MoveCell(uid.clone(), by))
    };
    let (move_left, move_right) = (move_by(-1), move_by(1));
    let remove = {
        let (send, uid) = (send.clone(), uid.clone());
        move || {
            let cells: Vec<String> = lv.get().cells.into_iter().map(|c| c.uid).collect();
            let at = cells.iter().position(|c| *c == uid).unwrap_or(0);
            send(LayoutEdit::RemoveCell(uid.clone()));
            // The neighbour takes the selection, so the panel stays put.
            let left: Vec<String> = lv.get().cells.into_iter().map(|c| c.uid).collect();
            if !left.contains(&uid) {
                selected_cell.set(left.get(at.min(left.len().saturating_sub(1))).cloned());
            }
        }
    };
    let theme_style = Memo::new(move || cell.get().and_then(|c| c.theme_style));
    let set_style: SetStyle = {
        let (send, uid) = (send.clone(), uid.clone());
        Rc::new(move |style| send(LayoutEdit::CellStyle(uid.clone(), style)))
    };
    let set_align = {
        let (send, uid) = (send.clone(), uid.clone());
        move |v: String| send(LayoutEdit::CellAlign(uid.clone(), Some(v)))
    };
    // This layout is one deeper than the editor it is in; its cells' content
    // may nest only as far as the rest of the depth allows.
    let layout_depth = nesting.depth + 1;
    let open_editor = {
        let (edit, uid) = (edit.clone(), uid.clone());
        move || {
            let (edit, done_uid) = (edit.clone(), uid.clone());
            nesting.cells.open(CellRequest {
                label: label.get(),
                depth: layout_depth,
                blocks: content_of(&uid),
                done: Rc::new(move |blocks: Vec<Block>| {
                    edit(LayoutEdit::CellContent {
                        uid: done_uid.clone(),
                        blocks,
                        depth: layout_depth,
                    })
                }),
            });
        }
    };

    let size = |label, hint, placeholder, at: Breakpoint, picks| {
        let (e, u) = (edit.clone(), uid.clone());
        SizeField {
            label,
            hint,
            placeholder,
            use_: SizeUse::Track,
            value: Rc::new(move || {
                field(match at {
                    Breakpoint::Wide => |c: &CellView| c.size.clone(),
                    Breakpoint::Medium => |c: &CellView| c.size_medium.clone(),
                    Breakpoint::Narrow => |c: &CellView| c.size_narrow.clone(),
                })
            }),
            set: Rc::new(move |text| e(LayoutEdit::CellSize(u.clone(), at, text))),
            picks,
            read_only,
        }
    };
    let wide = size(
        "Width",
        "fr, %, px, rem, em, ch, vw or auto; empty: an equal share",
        "Equal share",
        Breakpoint::Wide,
        &SIZE_PICKS,
    );
    let medium = size(
        "On medium screens",
        "When not stacked there; empty: the width",
        "Same as wide",
        Breakpoint::Medium,
        &[],
    );
    let narrow = size(
        "On narrow screens",
        "When not stacked there; empty: the medium width",
        "Same as medium",
        Breakpoint::Narrow,
        &[],
    );
    let align_options: Vec<NodeHandle> = CELL_ALIGN_CHOICES
        .iter()
        .map(|&(v, text)| rsx! { option { value: v, {text} } })
        .collect();

    rsx! {
        div { class: "lycard__panel", role: "group", aria-label: {move || label.get()},
            div { class: "lycard__panel-head",
                strong { {move || label.get()} }
                span { class: "figcard__spacer" }
                button { class: "figcard__link", r#type: "button",
                    disabled: {move || read_only.get() || ends.get().0},
                    onclick: move_left, "\u{2039} Move left" }
                button { class: "figcard__link", r#type: "button",
                    disabled: {move || read_only.get() || ends.get().1},
                    onclick: move_right, "Move right \u{203a}" }
                button { class: "btn btn--primary", r#type: "button", style: "width:auto",
                    disabled: {move || read_only.get()},
                    onclick: open_editor, "Edit content" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    title: "A layout keeps at least one cell; Remove layout takes it out",
                    disabled: {move || read_only.get() || ends.get() == (true, true)},
                    onclick: remove, "Remove cell" }
            }
            div { class: "lycard__grid",
                {size_field(__scope, wide)}
                {size_field(__scope, medium)}
                {size_field(__scope, narrow)}
                label { class: "lyfield", "Vertical alignment"
                    select {
                        disabled: {move || read_only.get()},
                        value: {move || field(|c| c.align.clone())},
                        oninput: set_align,
                        {align_options}
                    }
                }
                {style_menu(__scope, Placing::Field, "cell", nesting.cells.styles, read_only, theme_style, set_style)}
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}
