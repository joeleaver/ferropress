//! The post/page editor's meta strip fields that are rinch form components: Status
//! (every entry), and the page-only Parent, Template and Order. Each component's own
//! label names its control; `.metaitem` lays label and control out on one line.
//!
//! The option lists are [`Memo`]s, so a `Select` is rebuilt only when its *list*
//! changes (the pages or templates loading, another page opened) — not on every pick,
//! which would drop the keyboard focus from the control the author is using.

use rinch::prelude::*;

use super::api;
use super::select_options::{
    empty_label, opt_id, opt_value, parent_options, status_options, template_options,
};

/// The Status picker.
#[component]
pub(super) fn status_field(status: Signal<String>) -> NodeHandle {
    rsx! {
        div { class: "metaitem",
            Select {
                label: "Status",
                data: status_options(),
                value_fn: move || status.get(),
                onchange: move |v: String| status.set(v),
            }
        }
    }
}

/// The page-only Parent, Template and Order fields.
#[component]
pub(super) fn page_meta_fields(
    page_list: Signal<Vec<api::PageSummary>>,
    current_id: Signal<Option<u64>>,
    parent: Signal<Option<u64>>,
    templates: Signal<Vec<api::TemplateOption>>,
    template: Signal<String>,
    menu_order: Signal<String>,
) -> NodeHandle {
    // Every page except this one and its own subtree (the server also rejects a
    // cycle); the empty value means top-level.
    let parents =
        Memo::new(move || parent_options(&page_list.get(), current_id.get(), parent.get()));
    // The theme's page templates (the server sends "Default" as the empty value).
    let template_list = Memo::new(move || template_options(&templates.get()));

    rsx! {
        div { class: "editor__metagroup",
            div { class: "metaitem",
                Select {
                    label: "Parent",
                    data: {move || parents.get()},
                    placeholder: {move || empty_label(&parents.get())},
                    value_fn: move || opt_value(parent.get()),
                    onchange: move |v: String| parent.set(opt_id(&v)),
                }
            }
            div { class: "metaitem",
                Select {
                    label: "Template",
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
