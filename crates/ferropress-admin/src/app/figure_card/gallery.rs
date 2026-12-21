//! The gallery card: its images in the gallery's columns, each with its caption and
//! buttons to move it earlier or later or take it out, an Add tile, and a bar with
//! enlarge on click, the columns choice and Remove gallery.

use std::rc::Rc;

use ferropress_core::block::Block;
use ferropress_editor_bridge::figure_edit::image_from_media_url;
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::model::{
    GalleryEdit, ImageEdit, column_choices, columns_value, edit_gallery, gallery_enlarges,
    image_view,
};
use super::style_menu::{BlockStyles, card_style};
use super::{apply, current};
use crate::app::media_picker::{Chosen, Picker};

/// One image tile: what keys it (its uid) and the picture it shows.
#[derive(Clone, PartialEq)]
struct Tile {
    uid: String,
    media: String,
    alt: String,
}

fn tiles(block: Option<&Block>) -> Vec<Tile> {
    block
        .map(|b| {
            b.children
                .iter()
                .filter_map(|c| {
                    let view = image_view(c)?;
                    Some(Tile {
                        uid: c.uid.clone(),
                        media: view.media,
                        alt: view.alt,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The caption of the image `uid` in `block`.
fn caption_of(block: Option<&Block>, uid: &str) -> String {
    block
        .and_then(|b| b.children.iter().find(|c| c.uid == uid))
        .and_then(image_view)
        .map(|v| v.caption)
        .unwrap_or_default()
}

/// `(is first, is last)` for the image `uid`.
fn ends(block: Option<&Block>, uid: &str) -> (bool, bool) {
    let Some(b) = block else {
        return (true, true);
    };
    let i = b.children.iter().position(|c| c.uid == uid);
    (i == Some(0), i == Some(b.children.len().saturating_sub(1)))
}

/// The bar's count: "Gallery · 3 images".
fn count_label(n: usize) -> String {
    match n {
        1 => "Gallery \u{b7} 1 image".to_owned(),
        n => format!("Gallery \u{b7} {n} images"),
    }
}

#[component]
pub(super) fn gallery_card(ctx: NodeViewCtx, picker: Picker, styles: BlockStyles) -> NodeHandle {
    let error = Signal::new(String::new());
    let edit: Edit = {
        let ctx = ctx.clone();
        Rc::new(move |e: GalleryEdit| apply(&ctx, error, |b| edit_gallery(b, e)))
    };
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let (c1, c2, c3, c4, c5, c6) = (
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
        ctx.clone(),
    );
    let (e_add, e_cols, e_enlarge) = (edit.clone(), edit.clone(), edit.clone());
    let set_columns = move |v: String| e_cols(GalleryEdit::Columns(v));

    let add = move || {
        let edit = e_add.clone();
        picker.open(
            "Add to gallery",
            "Add image",
            Rc::new(move |chosen: Chosen| {
                if let Some(image) = image_from_media_url(&chosen.url, &chosen.alt) {
                    edit(GalleryEdit::Add(image));
                }
            }),
        );
    };
    let remove = move || {
        c5.delete();
    };
    let options: Vec<NodeHandle> = column_choices()
        .into_iter()
        .map(|(value, label)| rsx! { option { value: value, {label} } })
        .collect();

    let style_menu = card_style(__scope, &ctx, "gallery", styles, error);
    rsx! {
        figure {
            class: "figcard",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            div {
                class: "figcard__grid",
                style: {move || {
                    let cols = columns_value(&current(&c1).unwrap_or_else(empty));
                    format!("--cols:{}", if cols.is_empty() { "3".to_owned() } else { cols })
                }},
                for tile in tiles(current(&c2).as_ref()) {
                    div { key: tile.uid.clone(), class: "figcard__cell",
                        {gallery_tile(__scope, ctx.clone(), edit.clone(), tile.clone())}
                    }
                }
                button { class: "figcard__add", r#type: "button",
                    disabled: {move || read_only.get() || !picker.can_upload()},
                    onclick: add, "+ Add image" }
            }
            div { class: "figcard__bar",
                span { {move || count_label(tiles(current(&c3).as_ref()).len())} }
                {style_menu}
                label { class: "figcard__check",
                    title: "Opens each picture full size in an overlay, with next and previous",
                    input {
                        r#type: "checkbox",
                        checked: {move || current(&c6).is_some_and(|b| gallery_enlarges(&b))},
                        disabled: {move || read_only.get()},
                        oninput: move |v: String| e_enlarge(GalleryEdit::Enlarge(v == "true")),
                    }
                    "Enlarge on click"
                }
                span { class: "figcard__spacer" }
                label { class: "figcard__columns", "Columns"
                    select {
                        disabled: {move || read_only.get()},
                        value: {move || current(&c4).map(|b| columns_value(&b)).unwrap_or_default()},
                        oninput: set_columns,
                        {options}
                    }
                }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()}, onclick: remove, "Remove gallery" }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}

/// A gallery edit, shared by the card and its tiles.
type Edit = Rc<dyn Fn(GalleryEdit)>;

/// One image of the gallery: the picture, its move and remove buttons, its caption.
#[component]
fn gallery_tile(ctx: NodeViewCtx, edit: Edit, tile: Tile) -> NodeHandle {
    let read_only = ctx.read_only;
    let (c1, c2, c3, c4) = (ctx.clone(), ctx.clone(), ctx.clone(), ctx.clone());
    let (u1, u2, u3, u4) = (
        tile.uid.clone(),
        tile.uid.clone(),
        tile.uid.clone(),
        tile.uid.clone(),
    );
    let earlier = {
        let (e, uid) = (edit.clone(), tile.uid.clone());
        move || e(GalleryEdit::Shift(uid.clone(), -1))
    };
    let later = {
        let (e, uid) = (edit.clone(), tile.uid.clone());
        move || e(GalleryEdit::Shift(uid.clone(), 1))
    };
    let remove = {
        let (e, uid) = (edit.clone(), tile.uid.clone());
        move || e(GalleryEdit::Remove(uid.clone()))
    };
    let recaption = {
        let (e, uid) = (edit.clone(), tile.uid.clone());
        move |v: String| e(GalleryEdit::Image(uid.clone(), ImageEdit::Caption(v)))
    };
    rsx! {
        div { class: "figcard__tile",
            img { src: ferropress_core::media_url(&tile.media), alt: tile.alt.clone() }
            div { class: "figcard__cell-tools",
                button { r#type: "button", title: "Move earlier", aria-label: "Move earlier",
                    disabled: {move || read_only.get() || ends(current(&c1).as_ref(), &u1).0},
                    onclick: earlier, "\u{2039}" }
                button { r#type: "button", title: "Move later", aria-label: "Move later",
                    disabled: {move || read_only.get() || ends(current(&c2).as_ref(), &u2).1},
                    onclick: later, "\u{203a}" }
                // The last image stays (a gallery holds at least one): Remove
                // gallery takes the whole figure out.
                button { r#type: "button", title: "Remove from gallery", aria-label: "Remove from gallery",
                    disabled: {move || read_only.get() || ends(current(&c4).as_ref(), &u4) == (true, true)},
                    onclick: remove, "\u{2715}" }
            }
            textarea { class: "figcard__caption", rows: "1", aria-label: "Caption", placeholder: "Caption",
                disabled: {move || read_only.get()},
                value: {move || caption_of(current(&c3).as_ref(), &u3)},
                onchange: recaption }
        }
    }
}

/// A block with no gallery fields, for a figure that can't be read.
fn empty() -> Block {
    ferropress_editor_bridge::figure_edit::gallery_of(Vec::new())
}
