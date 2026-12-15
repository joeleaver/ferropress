//! The block handle's "+" menu (`block_handles`): the blocks it adds, then, in a
//! form's body, the form's fields and submit button, or in a post or page the site's
//! forms to show, then the layouts, each drawn as its row of cells.

use std::rc::Rc;

use ferropress_core::forms::FormStatus;
use rinch::prelude::*;

use super::add_menu::{AddChoice, preset_shares};
use super::block_handles::BlockHover;
use crate::app::Load;
use crate::app::figure_card::Body;

/// The menu's items. `add` adds a choice below the block the menu is for; `embed`
/// adds the form it is given.
#[component]
pub(super) fn add_menu_items(
    add: Rc<dyn Fn(AddChoice)>,
    embed: Rc<dyn Fn(String)>,
    hover: BlockHover,
) -> NodeHandle {
    let item = |choice: AddChoice| {
        let add = add.clone();
        move || add(choice)
    };
    let blocks: Vec<NodeHandle> = AddChoice::BLOCKS
        .into_iter()
        .map(|choice| {
            let on = item(choice);
            rsx! { button { role: "menuitem", r#type: "button", onclick: on, {choice.label()} } }
        })
        .collect();
    let extra = match hover.body {
        Body::Form(_) => form_inputs(__scope, &item),
        Body::Entry(choices) => {
            let embed = embed.clone();
            rsx! {
                div { role: "group", aria-label: "Form",
                    span { class: "blkmenu__sep", role: "separator" }
                    span { class: "blkmenu__group", "Form" }
                    match choices.load.get() {
                        Load::Loading => p { class: "blkmenu__note", "Reading the site\u{2019}s forms\u{2026}" },
                        Load::Error => p { class: "blkmenu__note", "The site\u{2019}s forms couldn\u{2019}t be read." },
                        Load::Ready => div {
                            if choices.forms.get().iter().all(|f| f.trashed) {
                                p { class: "blkmenu__note", "No forms yet. Make one under Forms." }
                            }
                            for f in choices.forms.get().into_iter().filter(|f| !f.trashed) {
                                button { key: f.uuid.clone(), role: "menuitem", r#type: "button",
                                    onclick: {
                                        let embed = embed.clone();
                                        let uuid = f.uuid.clone();
                                        move || embed(uuid.clone())
                                    },
                                    {f.title.clone()}
                                    if f.status == FormStatus::Closed {
                                        small { " (closed)" }
                                    }
                                }
                            }
                        },
                    }
                }
            }
        }
    };
    let layouts: Vec<NodeHandle> = AddChoice::layouts()
        .into_iter()
        .map(|choice| {
            let on = item(choice);
            let cells: Vec<NodeHandle> = match choice {
                AddChoice::Layout(preset) => preset_shares(preset)
                    .into_iter()
                    .map(|grow| rsx! { span { class: "blkmenu__cell", style: format!("flex-grow:{grow}") } })
                    .collect(),
                _ => Vec::new(),
            };
            rsx! {
                button {
                    class: "blkmenu__layout",
                    role: "menuitem",
                    r#type: "button",
                    title: {format!("Layout: {}", choice.label())},
                    aria-label: {format!("Layout, {}", choice.label())},
                    disabled: !choice.fits_at(hover.depth),
                    onclick: on,
                    span { class: "blkmenu__cells", {cells} }
                    span { class: "blkmenu__layout-label", {choice.label()} }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "blkmenu", role: "menu", aria-label: "Add a block below",
            {blocks}
            {extra}
            span { class: "blkmenu__sep", role: "separator" }
            span { class: "blkmenu__group", "Layout" }
            div { class: "blkmenu__layouts", {layouts} }
        }
    }
}

/// A form's inputs: a field of each kind, then its submit button.
fn form_inputs<F: Fn() + 'static>(
    scope: &mut RenderScope,
    item: &dyn Fn(AddChoice) -> F,
) -> NodeHandle {
    let __scope = scope;
    let buttons: Vec<NodeHandle> = AddChoice::fields()
        .into_iter()
        .map(|choice| {
            let on = item(choice);
            rsx! { button { role: "menuitem", r#type: "button", onclick: on, {choice.label()} } }
        })
        .collect();
    rsx! {
        div { role: "group", aria-label: "Fields",
            span { class: "blkmenu__sep", role: "separator" }
            span { class: "blkmenu__group", "Fields" }
            {buttons}
        }
    }
}
