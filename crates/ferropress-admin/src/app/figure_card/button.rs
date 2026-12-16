//! The button card (`design/revamp/button.html`): the button drawn where it will
//! sit, its label typed into the button itself, the link it goes to with the
//! new-window choice, and a bar with the alignment and Remove. The label and link
//! keep what was typed when they lose focus (or on Enter), so each is one undo
//! step; the link field says what is wrong while the author types.

use ferropress_editor_bridge::button_edit::{
    button_parts, link_problem, set_button_align, set_button_href, set_button_label,
    set_button_new_window,
};
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::style_menu::{BlockStyles, card_style};
use super::{apply, current};

/// The alignment buttons: label and the block's `align` value (`None` is the
/// theme's default placement).
const ALIGNMENTS: [(&str, Option<&str>); 4] = [
    ("None", None),
    ("Left", Some("left")),
    ("Center", Some("center")),
    ("Right", Some("right")),
];

/// A button's fields as the card shows them.
#[derive(Clone, Debug, Default, PartialEq)]
struct ButtonView {
    label: String,
    href: String,
    align: Option<String>,
    new_window: bool,
}

/// The button's fields now, or empty ones while it can't be read.
fn view(ctx: &NodeViewCtx) -> ButtonView {
    current(ctx)
        .as_ref()
        .and_then(|b| {
            button_parts(b).map(|(label, href, align, new_window)| ButtonView {
                label: label.to_owned(),
                href: href.to_owned(),
                align: align.map(str::to_owned),
                new_window,
            })
        })
        .unwrap_or_default()
}

/// The card's class: its alignment shows as it will on the page.
fn card_class(align: Option<&str>) -> String {
    match align {
        Some(a) => format!("figcard btcard btcard--{a}"),
        None => "figcard btcard".to_owned(),
    }
}

#[component]
pub(super) fn button_card(ctx: NodeViewCtx, styles: BlockStyles) -> NodeHandle {
    let error = Signal::new(String::new());
    // What the link field holds while the author types, checked as they go.
    let typed = Signal::new(Option::<String>::None);
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let now = {
        let ctx = ctx.clone();
        Memo::new(move || view(&ctx))
    };
    let remover = ctx.clone();
    let set_label = {
        let ctx = ctx.clone();
        move |text: String| apply(&ctx, error, |b| set_button_label(b, &text))
    };
    let set_href = {
        let ctx = ctx.clone();
        move |text: String| {
            apply(&ctx, error, |b| set_button_href(b, &text));
            // A link kept ends the typing; a refused one stays in the field,
            // marked, beside the reason.
            if error.get().is_empty() {
                typed.set(None);
            }
        }
    };
    let set_window = {
        let ctx = ctx.clone();
        move |on: bool| apply(&ctx, error, |b| set_button_new_window(b, on))
    };
    // The refusal of an edit, else what is wrong with the link being typed (or
    // the one held: a new button has none yet).
    let message = Memo::new(move || {
        let refused = error.get();
        if !refused.is_empty() {
            return refused;
        }
        let link = typed.get().unwrap_or_else(|| now.get().href);
        link_problem(&link).unwrap_or_default()
    });
    let alignments: Vec<NodeHandle> = ALIGNMENTS
        .iter()
        .map(|&(label, value)| {
            let ctx = ctx.clone();
            rsx! {
                button { r#type: "button",
                    aria-pressed: {move || if now.get().align.as_deref() == value { "true" } else { "false" }},
                    disabled: {move || read_only.get()},
                    onclick: move || apply(&ctx, error, |b| set_button_align(b, value)),
                    {label}
                }
            }
        })
        .collect();
    let style_menu = card_style(__scope, &ctx, "button", styles, error);
    rsx! {
        figure {
            class: {move || card_class(now.get().align.as_deref())},
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            div { class: "btcard__stage",
                input {
                    class: "btcard__label",
                    r#type: "text",
                    aria-label: "Button label",
                    disabled: {move || read_only.get()},
                    value: {move || now.get().label},
                    onchange: move |v: String| set_label(v),
                }
            }
            div { class: "btcard__link",
                span { "Goes to" }
                input {
                    r#type: "text",
                    aria-label: "Button link",
                    placeholder: "https://\u{2026}, mailto:\u{2026} or /a-page",
                    aria-invalid: {move || if message.get().is_empty() { "false" } else { "true" }},
                    disabled: {move || read_only.get()},
                    value: {move || now.get().href},
                    oninput: move |v: String| {
                        error.set(String::new());
                        typed.set(Some(v));
                    },
                    onchange: move |v: String| set_href(v),
                }
                label { class: "btcard__window",
                    input {
                        r#type: "checkbox",
                        disabled: {move || read_only.get()},
                        checked: {move || now.get().new_window},
                        oninput: move |v: String| set_window(v == "true"),
                    }
                    "Open in a new window"
                }
            }
            div { class: "figcard__bar",
                span { "Align" }
                div { class: "figcard__group", role: "group", aria-label: "Alignment", {alignments} }
                {style_menu}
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
