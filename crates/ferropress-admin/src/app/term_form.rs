//! The term form's fields (Name, Slug, Description, Parent) as rinch form
//! components, stacked one above the other: the form sits in a narrow column
//! beside the term table (`terms_list`), so each field shows its own label over
//! its control.
//!
//! Every edit is refused while a save is in flight (the `saving` guard), and marks
//! the form dirty for the unsaved-changes guards.

use rinch::prelude::*;

use super::select_options::{empty_label, opt_id, opt_value, term_parent_options};
use super::{TermsViewCtx, term_editor_taxonomy_hierarchical};

/// The name field's element id: a save or delete returns focus to it, ready
/// for the next term.
pub(super) const TERM_NAME_FIELD_ID: &str = "term-editor-name";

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

/// The term form's fields.
#[component]
pub(super) fn term_fields(tv: TermsViewCtx) -> NodeHandle {
    // Rebuilt only when the list or the term changes, not on each pick (see
    // `meta_fields`).
    let parents = Memo::new(move || {
        term_parent_options(&tv.list.get(), tv.edit_id.get(), tv.edit_parent.get())
    });

    rsx! {
        div { class: "termform__fields",
            div { class: "termform__field",
                TextInput {
                    label: "Name",
                    id: TERM_NAME_FIELD_ID,
                    value_fn: move || tv.edit_name.get(),
                    oninput: move |v: String| edit(tv, || tv.edit_name.set(v)),
                }
            }
            div { class: "termform__field",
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
                    p { class: "termform__help",
                        "Changing the slug moves this archive's URL (and its subcategories') immediately; the old URL redirects to the new one."
                    }
                }
            }
            // Flat taxonomies (tags) have no Parent field (SF10).
            if term_editor_taxonomy_hierarchical(tv) {
                div { class: "termform__field",
                    Select {
                        label: "Parent",
                        data: {move || parents.get()},
                        placeholder: {move || empty_label(&parents.get())},
                        value_fn: move || opt_value(tv.edit_parent.get()),
                        onchange: move |v: String| edit(tv, || tv.edit_parent.set(opt_id(&v))),
                    }
                }
            }
            div { class: "termform__field",
                Textarea {
                    label: "Description",
                    min_rows: 3,
                    value_fn: move || tv.edit_description.get(),
                    oninput: move |v: String| edit(tv, || tv.edit_description.set(v)),
                }
            }
        }
    }
}
