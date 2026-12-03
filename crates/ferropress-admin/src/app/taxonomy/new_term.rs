//! "+ New category" under a hierarchical taxonomy's checklist (WordPress's "Add
//! New Category"): a name and an optional parent, created through the terms API
//! and ticked on the open post at once, so an author never has to leave the post
//! to file it somewhere new.
//!
//! Creating a term needs `ManageTerms` (Editor and up), so the form is offered only
//! to those roles; the server enforces it regardless.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::assign::set_term_assigned;
use super::view_model::singularize;
use super::vocab::refresh_vocab;
use super::{TermsCtx, VocabLoad};
use crate::api;
use crate::app::select_options::{empty_label, opt_id, opt_value, term_parent_options};
use crate::app::{focus_field, is_editor_plus};

/// Whether the signed-in role may add terms from the editor (a display hint, like
/// the nav's role checks).
pub(in crate::app) fn can_add_terms(terms: TermsCtx) -> bool {
    is_editor_plus(&terms.auth.me_user.get())
}

/// The name field's element id, per taxonomy.
fn name_field_id(taxonomy_key: &str) -> String {
    format!("new-term-name-{taxonomy_key}")
}

/// What a failed create tells the author. The server's duplicate-slug refusal is
/// rephrased; anything else is already a sentence meant for people.
fn create_error_text(message: &str, tax: &api::TaxonomyDto) -> String {
    if message.contains("already exists") {
        format!(
            "A {} with that name already exists there. Tick it in the list instead.",
            singularize(&tax.label)
        )
    } else {
        message.to_owned()
    }
}

/// The new-term form's own state.
#[derive(Clone, Copy)]
struct Form {
    /// The document the form was opened on; it shows only while that document is
    /// still the open one, so it never carries over to the next post.
    open_on: Signal<Option<u64>>,
    name: Signal<String>,
    parent: Signal<Option<u64>>,
    /// The document a create is in flight for, if any. Busy only while that is
    /// still the open document, so a slow reply never locks the next post's form.
    creating: Signal<Option<u64>>,
    error: Signal<String>,
}

impl Form {
    fn is_open(self, terms: TermsCtx) -> bool {
        self.open_on.get() == Some(terms.document.get())
    }

    fn is_creating(self, terms: TermsCtx) -> bool {
        self.creating.get() == Some(terms.document.get())
    }
}

/// Create the typed term, then tick it on the post that was open when the author
/// asked for it, and refresh the checklist so its row appears.
fn create(form: Form, terms: TermsCtx, tax: api::TaxonomyDto) {
    if form.is_creating(terms) {
        return;
    }
    let name = form.name.get().trim().to_owned();
    if name.is_empty() {
        form.error.set(format!(
            "Type a name for the new {}.",
            singularize(&tax.label)
        ));
        focus_field(&name_field_id(&tax.key));
        return;
    }
    let parent = form.parent.get();
    let document = terms.document.get();
    let auth = terms.auth;
    form.creating.set(Some(document));
    form.error.set(String::new());
    spawn_local(async move {
        let result = api::create_term(&tax.key, &name, None, "", parent).await;
        if form.creating.get() == Some(document) {
            form.creating.set(None);
        }
        // A reply for a post the editor has since left touches nothing the
        // author may now be typing into; the new category still joins the list.
        let still_open = terms.document.get() == document;
        match result {
            Ok(created) => {
                if still_open {
                    form.name.set(String::new());
                    form.parent.set(None);
                    let term = api::TermRefDto {
                        id: created.id,
                        name: created.name,
                        slug: created.slug,
                        taxonomy: tax.key.clone(),
                    };
                    set_term_assigned(terms, term, true);
                }
                refresh_vocab(terms, auth);
                if still_open && form.is_open(terms) {
                    focus_field(&name_field_id(&tax.key));
                }
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(m)) if still_open => {
                form.error.set(create_error_text(&m, &tax))
            }
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

/// The "+ New category" button, and the form it opens.
#[component]
pub(in crate::app) fn NewTermForm(tax: api::TaxonomyDto, terms: TermsCtx) -> NodeHandle {
    let form = Form {
        open_on: Signal::new(None),
        name: Signal::new(String::new()),
        parent: Signal::new(None),
        creating: Signal::new(None),
        error: Signal::new(String::new()),
    };
    let one = singularize(&tax.label);
    // Rebuilt only when the vocabulary changes, not on each pick.
    let key = tax.key.clone();
    let parents = Memo::new(move || {
        let trees = terms.hierarchical_terms.get();
        term_parent_options(
            trees.get(&key).map(Vec::as_slice).unwrap_or(&[]),
            None,
            None,
        )
    });
    let field_id = name_field_id(&tax.key);
    let open_label = format!("+ New {one}");
    let add_label = format!("Add new {one}");
    let name_label = format!("New {one} name");
    let parent_label = format!("Parent {one}");
    let tax_create = tax.clone();
    let tax_submit = tax.clone();
    rsx! {
        div { class: "newterm",
            if form.is_open(terms) {
                div { class: "newterm__form",
                    TextInput {
                        label: name_label.clone(),
                        id: field_id.clone(),
                        value_fn: move || form.name.get(),
                        oninput: move |v: String| form.name.set(v),
                        onsubmit: {
                            let tax = tax_submit.clone();
                            move || create(form, terms, tax.clone())
                        },
                    }
                    // Only a vocabulary that has loaded offers parents to pick.
                    if matches!(terms.vocab_load.get(), VocabLoad::Ready) && parents.get().len() > 1 {
                        Select {
                            label: parent_label.clone(),
                            data: {move || parents.get()},
                            placeholder: {move || empty_label(&parents.get())},
                            value_fn: move || opt_value(form.parent.get()),
                            onchange: move |v: String| form.parent.set(opt_id(&v)),
                        }
                    }
                    if !form.error.get().is_empty() {
                        p { class: "panelerror", role: "alert", {|| form.error.get()} }
                    }
                    div { class: "newterm__actions",
                        button {
                            class: "btn btn--primary",
                            disabled: {move || form.is_creating(terms)},
                            onclick: {
                                let tax = tax_create.clone();
                                move || create(form, terms, tax.clone())
                            },
                            {move || if form.is_creating(terms) { "Adding\u{2026}".to_owned() } else { add_label.clone() }}
                        }
                        button {
                            class: "btn btn--quiet",
                            onclick: move || {
                                form.open_on.set(None);
                                form.error.set(String::new());
                            },
                            "Cancel"
                        }
                    }
                }
            } else {
                button {
                    class: "btn btn--quiet newterm__open",
                    onclick: move || {
                        form.open_on.set(Some(terms.document.get()));
                        form.error.set(String::new());
                        focus_field(&name_field_id(&tax.key));
                    },
                    {open_label.clone()}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::create_error_text;
    use crate::api;

    fn categories() -> api::TaxonomyDto {
        api::TaxonomyDto {
            id: 1,
            key: "category".to_owned(),
            label: "Categories".to_owned(),
            hierarchical: true,
            multiple: true,
        }
    }

    #[test]
    fn a_duplicate_is_explained_in_the_authors_terms() {
        assert_eq!(
            create_error_text(
                "a sibling term with the slug \"news\" already exists",
                &categories()
            ),
            "A category with that name already exists there. Tick it in the list instead."
        );
    }

    #[test]
    fn other_messages_pass_through() {
        assert_eq!(
            create_error_text("You don't have permission to do that.", &categories()),
            "You don't have permission to do that."
        );
    }
}
