//! The term editor's fields (Name, Slug, Description, Parent) as rinch form
//! components. Each component carries its own label, so the field is named for
//! assistive tech; the visible row label in the `.setrow` grid's left column repeats
//! it for sight and is hidden from the accessibility tree (see the skin CSS).
//!
//! Every edit is refused while a save is in flight (the `saving` guard), and marks
//! the form dirty for the unsaved-changes guards.

use rinch::prelude::*;

use super::select_options::{empty_label, opt_id, opt_value, term_parent_options};
use super::{TermsViewCtx, term_editor_taxonomy_hierarchical};

/// The slug field's element id: a server error naming the slug focuses it.
pub(super) const TERM_SLUG_FIELD_ID: &str = "term-editor-slug";

/// Apply one edit unless a save is in flight.
fn edit(tv: TermsViewCtx, apply: impl FnOnce()) {
    if tv.saving.get() {
        return;
    }
    apply();
    tv.dirty.set(true);
}

/// The term editor's field panel.
#[component]
pub(super) fn term_fields(tv: TermsViewCtx) -> NodeHandle {
    // Rebuilt only when the list or the term changes, not on each pick (see
    // `meta_fields`).
    let parents = Memo::new(move || {
        term_parent_options(&tv.list.get(), tv.edit_id.get(), tv.edit_parent.get())
    });

    rsx! {
        div { class: "panel",
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Name" }
                div { class: "setrow__control",
                    TextInput {
                        label: "Name",
                        value_fn: move || tv.edit_name.get(),
                        oninput: move |v: String| edit(tv, || tv.edit_name.set(v)),
                    }
                }
            }
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Slug" }
                div { class: "setrow__control",
                    TextInput {
                        label: "Slug",
                        id: TERM_SLUG_FIELD_ID,
                        class: "field__mono",
                        spellcheck: false,
                        placeholder: {move || if tv.edit_id.get().is_none() { "auto from name" } else { "" }},
                        value_fn: move || tv.edit_slug.get(),
                        oninput: move |v: String| edit(tv, || tv.edit_slug.set(v)),
                    }
                    // Only meaningful once there IS an old URL to move away from — a
                    // brand new term has none yet.
                    if tv.edit_id.get().is_some() {
                        p { class: "setrow__help",
                            "Changing the slug moves this archive's URL immediately \u{2014} no redirect is recorded from the old one."
                        }
                    }
                }
            }
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Description" }
                div { class: "setrow__control",
                    Textarea {
                        label: "Description",
                        min_rows: 3,
                        value_fn: move || tv.edit_description.get(),
                        oninput: move |v: String| edit(tv, || tv.edit_description.set(v)),
                    }
                }
            }
            // Flat taxonomies (tags) have no Parent field (SF10).
            if term_editor_taxonomy_hierarchical(tv) {
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "Parent" }
                    div { class: "setrow__control",
                        Select {
                            label: "Parent",
                            data: {move || parents.get()},
                            placeholder: {move || empty_label(&parents.get())},
                            value_fn: move || opt_value(tv.edit_parent.get()),
                            onchange: move |v: String| edit(tv, || tv.edit_parent.set(opt_id(&v))),
                        }
                    }
                }
            }
        }
    }
}
