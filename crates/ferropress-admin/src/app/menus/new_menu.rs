//! The Menus cabinet's "+ New menu" button and the popover that names the menu
//! (rinch `Popover` + `TextInput`). Create (or Enter) makes the empty menu and opens
//! it in the menu editor; Cancel, Escape or a click outside close it unchanged.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::{api, select_field};
use super::MenuCtx;
use super::editor::open_menu_editor;

/// The name field's element id, so opening can move the keyboard into it.
const NAME_FIELD_ID: &str = "fp-new-menu-name";

/// The name the field is prefilled with.
const DEFAULT_NAME: &str = "New Menu";

/// The trimmed menu name to create, or `None` for a blank one.
fn new_menu_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The "+ New menu" button plus its naming popover.
#[component]
pub(super) fn new_menu_button(menu: MenuCtx) -> NodeHandle {
    let open = Signal::new(false);
    let name = Signal::new(String::new());
    let error = Signal::new(String::new());
    let creating = Signal::new(false);

    let close = move || {
        open.set(false);
        error.set(String::new());
    };
    let open_it = move || {
        if open.get() {
            close();
            return;
        }
        name.set(DEFAULT_NAME.to_owned());
        error.set(String::new());
        open.set(true);
        select_field(NAME_FIELD_ID);
    };
    let create = move || {
        if creating.get() {
            return;
        }
        let Some(menu_name) = new_menu_name(&name.get()) else {
            error.set("Give the menu a name.".to_owned());
            return;
        };
        creating.set(true);
        menu.notice.set(String::new());
        spawn_local(async move {
            match api::create_menu(&menu_name, None).await {
                Ok(m) => {
                    open.set(false);
                    open_menu_editor(m.id, menu);
                }
                Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
                Err(api::ApiError::Message(e)) => error.set(e),
            }
            creating.set(false);
        });
    };

    rsx! {
        Popover {
            opened_fn: move || open.get(),
            onclose: close,
            position: "bottom-end",
            width: "20rem",
            PopoverTarget {
                button {
                    class: "btn btn--primary", style: "width:auto",
                    aria-haspopup: "dialog",
                    aria-expanded: {move || if open.get() { "true" } else { "false" }},
                    onclick: open_it,
                    "\u{002B} New menu"
                }
            }
            PopoverDropdown {
                div { class: "popform", role: "dialog", aria-label: "New menu",
                    TextInput {
                        id: NAME_FIELD_ID,
                        label: "Menu name",
                        autocomplete: "off",
                        value_fn: move || name.get(),
                        oninput: move |v: String| {
                            name.set(v);
                            error.set(String::new());
                        },
                        onsubmit: create,
                    }
                    if !error.get().is_empty() {
                        p { class: "popform__error", role: "alert", {move || error.get()} }
                    }
                    div { class: "popform__actions",
                        span { class: "popform__spacer" }
                        button { class: "btn btn--quiet", style: "width:auto", onclick: close, "Cancel" }
                        button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: create,
                            {move || if creating.get() { "Creating\u{2026}" } else { "Create" }}
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::new_menu_name;

    #[test]
    fn a_name_is_trimmed_and_a_blank_one_refused() {
        assert_eq!(new_menu_name("  Footer  "), Some("Footer".to_owned()));
        assert_eq!(new_menu_name("   "), None);
        assert_eq!(new_menu_name(""), None);
    }
}
