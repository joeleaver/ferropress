//! The post/page editor's meta strip: Slug, Status and Featured image (every
//! entry), and the page-only Parent, Template and Order. `.metaitem` lays label and
//! control out on one line.
//!
//! A field a failed save names is outlined (`metaitem--invalid`, `slugbox--invalid`)
//! for as long as the banner shows that save's message; see [`editor_fields`].
//!
//! The option lists are [`Memo`]s, so a `Select` is rebuilt only when its *list*
//! changes (the pages or templates loading, another page opened) — not on every pick,
//! which would drop the keyboard focus from the control the author is using. For the
//! same reason the invalid outline is a class on the wrapper, not the `Select`'s own
//! `error` prop, which is read once when the `Select` renders.

use rinch::prelude::*;

use super::editor_fields::{self, EditorField};
use super::page_editor::PageMeta;
use super::select_options::{
    empty_label, opt_id, opt_value, parent_options, status_options, template_options,
};
use super::{EditorCtx, api, set_featured_via_picker};

/// The `class` of a `.metaitem` holding `field`'s control.
fn metaitem_class(ectx: EditorCtx, field: EditorField) -> String {
    editor_fields::field_class(ectx.invalid, ectx.notice, field, "metaitem")
}

/// The Slug field. While the slug follows the title it fills in as the title is
/// typed; typing here takes it over. Empty is allowed: the server then derives the
/// slug from the title, which the placeholder previews.
#[component]
pub(super) fn slug_field(ectx: EditorCtx) -> NodeHandle {
    let EditorCtx {
        title,
        slug,
        slug_follows,
        invalid,
        notice,
        ..
    } = ectx;
    let is_invalid = move || editor_fields::is_invalid(invalid, notice, EditorField::Slug);
    rsx! {
        div { class: "metaitem",
            label { r#for: editor_fields::SLUG_INPUT_ID, "Slug" }
            span { class: {move || editor_fields::field_class(invalid, notice, EditorField::Slug, "slugbox")},
                span { class: "slugbox__host", "/" }
                // A plain input, not a rinch `TextInput`: the "/" prefix sits inside
                // the field's box, which `TextInput` has no slot for. Controlled: the
                // reactive `value` reflects a load or the title it follows, and is
                // caret-safe (rinch writes the DOM property only when it differs).
                input {
                    id: editor_fields::SLUG_INPUT_ID,
                    value: {move || slug.get()},
                    placeholder: {move || editor_fields::slug_for_title(&title.get())},
                    spellcheck: "false",
                    aria-invalid: {move || if is_invalid() { "true" } else { "false" }},
                    aria-describedby: {move || if is_invalid() { editor_fields::ERROR_BANNER_ID } else { "" }},
                    oninput: move |v: String| editor_fields::edit_slug(slug, slug_follows, v),
                }
            }
        }
    }
}

/// The Status picker.
#[component]
pub(super) fn status_field(ectx: EditorCtx) -> NodeHandle {
    let status = ectx.status;
    rsx! {
        div { class: {move || metaitem_class(ectx, EditorField::Status)},
            Select {
                label: "Status",
                id: editor_fields::STATUS_ID,
                data: status_options(),
                value_fn: move || status.get(),
                onchange: move |v: String| status.set(v),
            }
        }
    }
}

/// The featured image: its thumbnail and Remove when set, else the picker button.
/// No public display yet (no theme) — stored for it.
#[component]
pub(super) fn featured_field(ectx: EditorCtx) -> NodeHandle {
    let featured = ectx.featured;
    rsx! {
        div { class: {move || metaitem_class(ectx, EditorField::FeaturedImage)},
            label { "Featured image" }
            // Native `if let`/`else` is reactive (tracks `featured`). Both buttons
            // carry the field's id, so a rejection focuses whichever is showing.
            if let Some(f) = featured.get() {
                div { class: "featured",
                    img { class: "featured__thumb", src: f.url, alt: "" }
                    button {
                        id: editor_fields::FEATURED_ID,
                        class: "btn btn--quiet", style: "width:auto",
                        onclick: move || featured.set(None),
                        "Remove"
                    }
                }
            } else {
                button {
                    id: editor_fields::FEATURED_ID,
                    class: "btn btn--quiet", style: "width:auto",
                    // Choosing an image needs the media library (Author+).
                    disabled: {move || !ectx.picker.can_upload()},
                    title: {move || if ectx.picker.can_upload() { "" } else { "Your role can\u{2019}t add images" }},
                    onclick: move || set_featured_via_picker(ectx),
                    "Set featured image"
                }
            }
        }
    }
}

/// The page-only Parent, Template and Order fields.
#[component]
pub(super) fn page_meta_fields(
    ectx: EditorCtx,
    meta: PageMeta,
    page_list: Signal<Vec<api::PageSummary>>,
    templates: Signal<Vec<api::TemplateOption>>,
) -> NodeHandle {
    let current_id = ectx.current_id;
    let PageMeta {
        parent,
        menu_order,
        template,
    } = meta;
    // Every page except this one and its own subtree (the server also rejects a
    // cycle); the empty value means top-level.
    let parents =
        Memo::new(move || parent_options(&page_list.get(), current_id.get(), parent.get()));
    // The theme's page templates (the server sends "Default" as the empty value).
    let template_list = Memo::new(move || template_options(&templates.get()));

    rsx! {
        div { class: "editor__metagroup",
            div { class: {move || metaitem_class(ectx, EditorField::Parent)},
                Select {
                    label: "Parent",
                    id: editor_fields::PARENT_ID,
                    data: {move || parents.get()},
                    placeholder: {move || empty_label(&parents.get())},
                    value_fn: move || opt_value(parent.get()),
                    onchange: move |v: String| parent.set(opt_id(&v)),
                }
            }
            div { class: {move || metaitem_class(ectx, EditorField::Template)},
                Select {
                    label: "Template",
                    id: editor_fields::TEMPLATE_ID,
                    data: {move || template_list.get()},
                    placeholder: {move || empty_label(&template_list.get())},
                    value_fn: move || template.get(),
                    onchange: move |v: String| template.set(v),
                }
            }
            // Held as a String (what the author typed); parsed to i32 on save. No
            // stepper buttons: the field's own arrow keys step it, as before.
            div { class: "metaitem",
                NumberInput {
                    label: "Order",
                    class: "metaitem__number",
                    step: 1.0,
                    hide_controls: true,
                    value_fn: move || menu_order.get(),
                    oninput: move |v: String| menu_order.set(v),
                }
            }
        }
    }
}
