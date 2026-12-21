//! The image card: the picture as it will sit (alignment and width), its caption
//! under it, and a bar with the alignment, enlarge on click, Replace and Remove, and
//! the alt text, link and width fields. The link field is off while the picture
//! enlarges: it then opens itself, full size.

use std::rc::Rc;

use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::model::{ALIGNMENTS, ImageEdit, ImageView, edit_image, image_view};
use super::style_menu::{BlockStyles, card_style};
use super::{apply, current};
use crate::app::media_picker::{Chosen, Picker};

/// The image's fields now, or empty ones while it can't be read.
fn view(ctx: &NodeViewCtx) -> ImageView {
    current(ctx)
        .as_ref()
        .and_then(image_view)
        .unwrap_or_default()
}

/// The card's class: its alignment shows as it will on the page.
fn card_class(align: Option<&str>) -> String {
    match align {
        Some(a) => format!("figcard figcard--{a}"),
        None => "figcard".to_owned(),
    }
}

#[component]
pub(super) fn image_card(ctx: NodeViewCtx, picker: Picker, styles: BlockStyles) -> NodeHandle {
    let error = Signal::new(String::new());
    let edit = {
        let ctx = ctx.clone();
        move |e: ImageEdit| apply(&ctx, error, |b| edit_image(b, e))
    };
    let missing = {
        let ctx = ctx.clone();
        move || current(&ctx).is_none()
    };
    let read_only = ctx.read_only;
    let selected = ctx.selected;

    let (c1, c2, c3, c4, c5, c6, c7, c8, c9, c10) = (
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
    );
    let (e1, e2, e3, e4, e5, e6, e7) = (
        edit.clone(),
        edit.clone(),
        edit.clone(),
        edit.clone(),
        edit.clone(),
        edit.clone(),
        edit.clone(),
    );
    let replace = move || {
        let edit = e6.clone();
        picker.open(
            "Replace image",
            "Use image",
            Rc::new(move |chosen: Chosen| {
                edit(ImageEdit::Media {
                    url: chosen.url,
                    alt: chosen.alt,
                })
            }),
        );
    };
    let remove = move || {
        c7.delete();
    };
    let alignments: Vec<NodeHandle> = ALIGNMENTS
        .iter()
        .map(|&(label, value)| {
            let c = ctx.clone();
            let edit = e1.clone();
            rsx! {
                button {
                    r#type: "button",
                    aria-pressed: {move || if view(&c).align.as_deref() == value { "true" } else { "false" }},
                    disabled: {move || read_only.get()},
                    onclick: move || edit(ImageEdit::Align(value)),
                    {label}
                }
            }
        })
        .collect();

    let style_menu = card_style(__scope, &ctx, "image", styles, error);
    rsx! {
        figure {
            class: {move || card_class(view(&c1).align.as_deref())},
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            if missing() {
                div { class: "figcard__missing", "This picture couldn\u{2019}t be read; remove it and insert it again." }
            } else {
                div { class: "figcard__frame",
                    img {
                        src: {move || ferropress_core::media_url(&view(&c2).media)},
                        alt: {move || view(&c2).alt},
                        width: {move || view(&c2).width},
                    }
                }
            }
            textarea {
                class: "figcard__caption",
                rows: "1",
                aria-label: "Caption",
                placeholder: "Write a caption",
                disabled: {move || read_only.get()},
                value: {move || view(&c3).caption},
                onchange: move |v: String| e2(ImageEdit::Caption(v)),
            }
            div { class: "figcard__bar",
                span { "Align" }
                div { class: "figcard__group", role: "group", aria-label: "Alignment", {alignments} }
                {style_menu}
                label { class: "figcard__check",
                    title: "Opens the picture full size in an overlay; it then can\u{2019}t link anywhere else",
                    input {
                        r#type: "checkbox",
                        checked: {move || view(&c8).enlarge},
                        disabled: {move || read_only.get()},
                        oninput: move |v: String| e7(ImageEdit::Enlarge(v == "true")),
                    }
                    "Enlarge on click"
                }
                span { class: "figcard__spacer" }
                button { class: "figcard__link", r#type: "button", disabled: {move || read_only.get() || !picker.can_upload()}, onclick: replace, "Replace" }
                button { class: "figcard__link figcard__link--danger", r#type: "button", disabled: {move || read_only.get()}, onclick: remove, "Remove" }
            }
            div { class: "figcard__fields",
                label { "Alt text"
                    input {
                        value: {move || view(&c4).alt},
                        placeholder: "Describe it; empty if decorative",
                        disabled: {move || read_only.get()},
                        onchange: move |v: String| e3(ImageEdit::Alt(v)),
                    }
                }
                label { "Link"
                    input {
                        value: {move || view(&c5).href},
                        placeholder: {move || if view(&c9).enlarge { "Opens full size" } else { "https://\u{2026}" }},
                        disabled: {move || read_only.get() || view(&c10).enlarge},
                        onchange: move |v: String| e4(ImageEdit::Href(v)),
                    }
                }
                label { "Width (px)"
                    input {
                        value: {move || view(&c6).width},
                        inputmode: "numeric",
                        placeholder: "Natural",
                        disabled: {move || read_only.get()},
                        onchange: move |v: String| e5(ImageEdit::Width(v)),
                    }
                }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}
