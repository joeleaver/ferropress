//! The spacer card: the space itself, drawn to its height, and a bar with the
//! height field, a few quick picks and Remove. The field says what is wrong while
//! the author types, and keeps the height when it loses focus (or on Enter), so a
//! height is one undo step.

use ferropress_core::SizeUse;
use ferropress_editor_bridge::layout_edit::edit_spacer;
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::layout_model::{HEIGHT_PICKS, size_problem, spacer_height, spacer_style};
use super::{apply, current};

/// The spacer's height now; empty while it can't be read.
fn height(ctx: &NodeViewCtx) -> String {
    current(ctx)
        .as_ref()
        .and_then(spacer_height)
        .unwrap_or_default()
}

#[component]
pub(super) fn spacer_card(ctx: NodeViewCtx) -> NodeHandle {
    let error = Signal::new(String::new());
    // What the field holds while the author types, checked as they go.
    let typed = Signal::new(Option::<String>::None);
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let now = {
        let ctx = ctx.clone();
        Memo::new(move || height(&ctx))
    };
    let remover = ctx.clone();
    let set = {
        let ctx = ctx.clone();
        move |text: String| {
            apply(&ctx, error, |b| edit_spacer(b, &text));
            // A height kept (or a pick) ends the typing; a refused one stays in
            // the field, marked, beside the reason.
            if error.get().is_empty() {
                typed.set(None);
            }
        }
    };
    let set_typed = set.clone();
    let problem = move || {
        typed
            .get()
            .map(|t| size_problem(SizeUse::Height, &t))
            .unwrap_or_default()
    };
    // The refusal of a kept height, else what is wrong with the one being typed.
    let message = Memo::new(move || {
        let refused = error.get();
        if refused.is_empty() {
            problem()
        } else {
            refused
        }
    });
    let picks: Vec<NodeHandle> = HEIGHT_PICKS
        .iter()
        .map(|&value| {
            let set = set.clone();
            rsx! {
                button { r#type: "button",
                    aria-pressed: {move || if now.get() == value { "true" } else { "false" }},
                    disabled: {move || read_only.get()},
                    onclick: move || set(value.to_owned()),
                    {value}
                }
            }
        })
        .collect();
    rsx! {
        figure { class: "figcard spcard",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            div { class: "spcard__space", style: {move || spacer_style(&now.get())},
                span { class: "spcard__label", {move || format!("Spacer, {}", now.get())} }
            }
            div { class: "figcard__bar",
                span { "Height" }
                input {
                    r#type: "text",
                    aria-label: "Spacer height",
                    aria-invalid: {move || if message.get().is_empty() { "false" } else { "true" }},
                    disabled: {move || read_only.get()},
                    value: {move || now.get()},
                    oninput: move |v: String| {
                        error.set(String::new());
                        typed.set(Some(v));
                    },
                    onchange: move |v: String| set_typed(v),
                }
                span { class: "lypicks", {picks} }
                span { class: "figcard__spacer" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()},
                    onclick: move || { remover.delete(); }, "Remove" }
            }
            if !message.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || message.get()} }
            }
        }
    }
}
