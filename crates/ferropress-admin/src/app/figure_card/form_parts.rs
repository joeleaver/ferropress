//! The other form cards (`design/revamp/forms.html`):
//!
//! - a form's submit button, drawn as the button with its label typed in place;
//! - a form shown in a post or page: its title and whether visitors can use it
//!   (open, closed, or in the trash so nothing shows), with Edit form, Change (to
//!   another form) and Remove (`docs/design/forms.md` 3.3).

use ferropress_core::forms::FormStatus;
use ferropress_editor_bridge::form_edit::{change_embed, edit_submit, embedded_form, submit_label};
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::{Body, apply, current};
use crate::api::EmbeddableForm;
use crate::app::Load;
use crate::app::form_choices::FormChoices;

#[component]
pub(super) fn submit_card(ctx: NodeViewCtx) -> NodeHandle {
    let error = Signal::new(String::new());
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let label = {
        let ctx = ctx.clone();
        Memo::new(move || current(&ctx).as_ref().and_then(submit_label))
    };
    let relabel = {
        let ctx = ctx.clone();
        move |v: String| apply(&ctx, error, |b| edit_submit(b, v))
    };
    let remover = ctx.clone();
    rsx! {
        figure { class: "figcard fmcard",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            div { class: "fmsubmit",
                span { class: "fmsubmit__button", {move || label.get().unwrap_or_default()} }
                input { r#type: "text", aria-label: "Button label",
                    disabled: {move || read_only.get() || label.get().is_none()},
                    value: {move || label.get().unwrap_or_default()},
                    onchange: relabel }
                span { class: "figcard__spacer" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()},
                    onclick: move || { remover.delete(); }, "Remove" }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}

/// What the embed card says under the form's title.
fn embed_state(choices: FormChoices, uuid: &str) -> (&'static str, String) {
    match (choices.load.get(), choices.find(uuid)) {
        (_, Some(f)) if f.trashed => (
            "trashed",
            "This form is in the trash, so visitors see nothing here.".to_owned(),
        ),
        (_, Some(f)) if f.status == FormStatus::Closed => (
            "closed",
            "Form, closed: visitors see its closed message.".to_owned(),
        ),
        (_, Some(_)) => ("open", "Form, taking submissions.".to_owned()),
        (Load::Loading, None) => ("open", "Reading the site\u{2019}s forms\u{2026}".to_owned()),
        (Load::Error, None) => (
            "open",
            "The site\u{2019}s forms couldn\u{2019}t be read.".to_owned(),
        ),
        (Load::Ready, None) => (
            "trashed",
            "This form no longer exists, so visitors see nothing here.".to_owned(),
        ),
    }
}

/// The forms an embed may change to: every one not in the trash but `uuid`.
fn others(choices: FormChoices, uuid: &str) -> Vec<EmbeddableForm> {
    choices.forms.with(|forms| {
        forms
            .iter()
            .filter(|f| !f.trashed && f.uuid != uuid)
            .cloned()
            .collect()
    })
}

#[component]
pub(super) fn embed_card(ctx: NodeViewCtx, body: Body) -> NodeHandle {
    let error = Signal::new(String::new());
    let picking = Signal::new(false);
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let uuid = {
        let ctx = ctx.clone();
        Memo::new(move || {
            current(&ctx)
                .as_ref()
                .and_then(embedded_form)
                .unwrap_or_default()
        })
    };
    let Body::Entry(choices) = body else {
        // A form never holds another (the server refuses it on save too).
        return rsx! {
            figure { class: "figcard fmembed", data-state: "trashed",
                span { class: "fmembed__sub", "A form can\u{2019}t hold another form; remove this one." }
            }
        };
    };
    if choices.load.get() != Load::Ready {
        choices.refresh();
    }
    let title = Memo::new(move || {
        choices
            .find(&uuid.get())
            .map(|f| f.title)
            .unwrap_or_else(|| "A form".to_owned())
    });
    let change = {
        let ctx = ctx.clone();
        move |to: String| {
            apply(&ctx, error, |b| change_embed(b, &to));
            picking.set(false);
        }
    };
    let remover = ctx.clone();
    rsx! {
        figure { class: "figcard fmembed",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            data-state: {move || embed_state(choices, &uuid.get()).0},
            span { class: "fmembed__glyph", aria-hidden: "true", "\u{2709}" }
            span { class: "fmembed__title", {move || title.get()} }
            span { class: "fmembed__acts",
                if choices.find(&uuid.get()).is_some() {
                    button { class: "figcard__link", r#type: "button",
                        onclick: move || choices.edit.set(Some(uuid.get())), "Edit form" }
                }
                button { class: "figcard__link", r#type: "button",
                    aria-expanded: {move || if picking.get() { "true" } else { "false" }},
                    disabled: {move || read_only.get()},
                    onclick: move || {
                        choices.refresh();
                        picking.update(|p| *p = !*p);
                    },
                    "Change" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()},
                    onclick: move || { remover.delete(); }, "Remove" }
            }
            span { class: "fmembed__sub", {move || embed_state(choices, &uuid.get()).1} }
            if picking.get() {
                div { class: "fmpick", role: "group", aria-label: "Show another form", style: "grid-column:1 / -1",
                    if others(choices, &uuid.get()).is_empty() {
                        p { class: "fmembed__sub", "No other form to show. Make one under Forms." }
                    }
                    for f in others(choices, &uuid.get()) {
                        button { key: f.uuid.clone(), r#type: "button",
                            onclick: {
                                let change = change.clone();
                                let to = f.uuid.clone();
                                move || change(to.clone())
                            },
                            span { {f.title.clone()} }
                            small { {if f.status == FormStatus::Closed { "Closed" } else { "Open" }} }
                        }
                    }
                }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", style: "grid-column:1 / -1", {move || error.get()} }
            }
        }
    }
}
