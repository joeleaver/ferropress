//! The Users screen's view: the masthead, then the account list, one account's
//! editor, or the new-account form (see `users` for the state and the writes).

use rinch::prelude::*;

use super::Load;
use super::select_options::{opt_id, opt_value};
use super::users::{Busy, Pane, UsersScreen};
use super::users_model::{self, UserForm, field_error, general_error};
use crate::api;

/// Apply one form edit, unless a write is in flight.
fn edit(screen: UsersScreen, apply: impl FnOnce(&mut UserForm)) {
    if screen.busy.get() == Busy::Idle {
        screen.form.update(apply);
    }
}

/// The whole Users view.
#[component]
pub(super) fn users_view(screen: UsersScreen) -> NodeHandle {
    let UsersScreen {
        list,
        load,
        pane,
        busy,
        done,
        ..
    } = screen;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    if pane.get() != Pane::List {
                        button {
                            class: "btn btn--quiet",
                            onclick: move || screen.back_to_list(),
                            "\u{2190} Users"
                        }
                        span { class: "masthead__sep", "\u{00B7}" }
                    }
                    span { class: "masthead__here",
                        {move || match pane.get() {
                            Pane::List => "Users".to_owned(),
                            Pane::New => "New user".to_owned(),
                            Pane::Edit => screen.form.with(|f| f.username.clone()),
                        }}
                    }
                    span { class: "masthead__spacer" }
                    match pane.get() {
                        Pane::List => button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || screen.start_new(),
                            "+ Add user"
                        },
                        Pane::New => button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || screen.create(),
                            {move || if busy.get() == Busy::Saving { "Adding\u{2026}" } else { "Add user" }}
                        },
                        Pane::Edit => button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || screen.save(),
                            {move || if busy.get() == Busy::Saving { "Saving\u{2026}" } else { "Save changes" }}
                        },
                    }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title",
                        {move || match pane.get() {
                            Pane::List => "Users".to_owned(),
                            Pane::New => "Add a user".to_owned(),
                            Pane::Edit => screen.form.with(|f| f.display_name.clone()),
                        }}
                    }
                    span { class: "galley__count",
                        {move || match (pane.get(), load.get()) {
                            (Pane::List, Load::Ready) => users_model::count_label(list.get().len()),
                            (Pane::Edit, _) => screen
                                .editing
                                .with(|e| e.as_ref().map(|e| api::role_label(&e.role)))
                                .unwrap_or_default(),
                            _ => String::new(),
                        }}
                    }
                }
                if !done.get().is_empty() {
                    div { class: "galley__state", role: "status", {move || done.get()} }
                }
                match pane.get() {
                    Pane::List => {user_list(__scope, screen)},
                    Pane::New => {new_user_form(__scope, screen)},
                    Pane::Edit => {user_editor(__scope, screen)},
                }
            }
        }
    }
}

/// The account list: one row per user; a click opens their editor.
#[component]
fn user_list(screen: UsersScreen) -> NodeHandle {
    let UsersScreen {
        list, load, error, ..
    } = screen;
    rsx! {
        div {
            if matches!(load.get(), Load::Loading) {
                div { class: "galley__state", "Loading\u{2026}" }
            }
            if matches!(load.get(), Load::Error) {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &[])}
                }
            }
            div { class: "galley__rows",
                for user in list.get() {
                    button {
                        key: user.id,
                        class: "row", style: "grid-template-columns: 1fr auto auto auto",
                        onclick: { let row = user.clone(); move || screen.start_edit(row.clone()) },
                        span {
                            span { class: "row__title", {user.display_name.clone()} }
                            span { class: "row__slug", {users_model::account_line(&user)} }
                        }
                        span { class: "row__time", {users_model::content_summary(&user)} }
                        span { class: "row__time", {api::role_label(&user.role)} }
                        span { class: "row__edit", "Edit \u{2192}" }
                    }
                }
            }
        }
    }
}

/// The name, email and role inputs (shared by the editor and the new form).
#[component]
fn account_fields(screen: UsersScreen, new: bool) -> NodeHandle {
    let error = screen.error;
    let own = !new && screen.editing_self();
    rsx! {
        div { class: "panel",
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Username" }
                div { class: "setrow__control",
                    if new {
                        TextInput {
                            label: "Username",
                            class: "field__mono",
                            spellcheck: false,
                            autocomplete: "off",
                            description: "Letters, digits and . _ - @. It can\u{2019}t be changed later.",
                            error: {move || field_error(&error.get(), "username")},
                            value_fn: move || screen.form.with(|f| f.username.clone()),
                            oninput: move |v: String| edit(screen, |f| f.username = v),
                        }
                    } else {
                        p { class: "row__slug", {move || screen.form.with(|f| f.username.clone())} }
                    }
                }
            }
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Display name" }
                div { class: "setrow__control",
                    TextInput {
                        label: "Display name",
                        placeholder: if new { "Same as the username" } else { "" },
                        description: "Shown as the byline on their posts.",
                        error: {move || field_error(&error.get(), "display_name")},
                        value_fn: move || screen.form.with(|f| f.display_name.clone()),
                        oninput: move |v: String| edit(screen, |f| f.display_name = v),
                    }
                }
            }
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Email" }
                div { class: "setrow__control",
                    TextInput {
                        label: "Email",
                        input_type: "email",
                        spellcheck: false,
                        autocomplete: "off",
                        error: {move || field_error(&error.get(), "email")},
                        value_fn: move || screen.form.with(|f| f.email.clone()),
                        oninput: move |v: String| edit(screen, |f| f.email = v),
                    }
                }
            }
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "Role" }
                div { class: "setrow__control",
                    Select {
                        label: "Role",
                        data: users_model::role_options(),
                        disabled: own,
                        description: if own { "You can\u{2019}t change your own role." } else { "" },
                        error: {move || field_error(&error.get(), "role")},
                        value_fn: move || screen.form.with(|f| f.role.clone()),
                        onchange: move |v: String| edit(screen, |f| f.role = v),
                    }
                }
            }
        }
    }
}

/// The password input (a new account's, or a new one for the edited account).
#[component]
fn password_field(screen: UsersScreen, label: String, description: String) -> NodeHandle {
    let error = screen.error;
    rsx! {
        PasswordInput {
            label: label.clone(),
            description: description.clone(),
            autocomplete: "new-password",
            error: {move || field_error(&error.get(), "password")},
            value_fn: move || screen.password.get(),
            visible_fn: move || screen.show_password.get(),
            ontoggle: move || screen.show_password.update(|v| *v = !*v),
            oninput: move |v: String| screen.password.set(v),
        }
    }
}

/// The new-account form.
#[component]
fn new_user_form(screen: UsersScreen) -> NodeHandle {
    let error = screen.error;
    rsx! {
        div {
            if !general_error(&error.get(), &["username", "display_name", "email", "role", "password"]).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &["username", "display_name", "email", "role", "password"])}
                }
            }
            {account_fields(__scope, screen, true)}
            div { class: "panel",
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "Password" }
                    div { class: "setrow__control",
                        {password_field(__scope, screen, "Password".to_owned(), "At least 8 characters. Share it with them privately.".to_owned())}
                    }
                }
            }
        }
    }
}

/// One account's editor: its fields, a new password, and delete.
#[component]
fn user_editor(screen: UsersScreen) -> NodeHandle {
    let UsersScreen {
        error,
        busy,
        editing,
        heir,
        list,
        ..
    } = screen;
    let own = screen.editing_self();
    let shown = ["display_name", "email", "role", "password", "reassign_to"];
    rsx! {
        div {
            if !general_error(&error.get(), &shown).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &shown)}
                }
            }
            {account_fields(__scope, screen, false)}
            div { class: "panel",
                h3 { class: "panel__title", "Password" }
                if own {
                    p { class: "panel__note",
                        "Change your own password from your profile (your name in the top bar)."
                    }
                } else {
                    div {
                        if editing.with(|e| e.as_ref().is_some_and(|u| !u.password_set)) {
                            p { class: "panel__note",
                                "They have no password yet, so they can\u{2019}t sign in until you set one."
                            }
                        }
                        {password_field(__scope, screen, "New password".to_owned(), "Setting it signs them out everywhere.".to_owned())}
                        button {
                            class: "btn",
                            style: "width:auto; margin-top:.6rem",
                            onclick: move || screen.set_password(),
                            {move || if busy.get() == Busy::SettingPassword { "Setting\u{2026}" } else { "Set password" }}
                        }
                    }
                }
            }
            div { class: "panel",
                h3 { class: "panel__title", "Delete user" }
                if own {
                    p { class: "panel__note", "You can\u{2019}t delete your own account." }
                } else {
                    match editing.get() {
                        Some(user) if user.authors_content() => {
                            let id = user.id;
                            div {
                                p { class: "panel__note",
                                    {format!(
                                        "{} is the author of {}. Choose who they\u{2019}ll belong to.",
                                        users_model::person_label(&user),
                                        users_model::content_summary(&user),
                                    )}
                                }
                                Select {
                                    label: "Give their content to",
                                    placeholder: "Choose a user",
                                    data: {move || users_model::heir_options(&list.get(), id)},
                                    error: {move || field_error(&error.get(), "reassign_to")},
                                    value_fn: move || opt_value(heir.get()),
                                    onchange: move |v: String| heir.set(opt_id(&v)),
                                }
                                {delete_button(__scope, screen, true)}
                            }
                        }
                        Some(_) => div {
                            p { class: "panel__note", "They haven\u{2019}t written any posts or pages." }
                            {delete_button(__scope, screen, false)}
                        },
                        None => "",
                    }
                }
            }
        }
    }
}

/// The Delete button. With content to hand on, it waits for an heir.
#[component]
fn delete_button(screen: UsersScreen, needs_heir: bool) -> NodeHandle {
    let UsersScreen { busy, heir, .. } = screen;
    rsx! {
        button {
            class: "btn btn--ghost",
            style: "width:auto; margin-top:.6rem",
            disabled: {move || busy.get() != Busy::Idle || (needs_heir && heir.get().is_none())},
            onclick: move || screen.delete(),
            {move || if busy.get() == Busy::Deleting { "Deleting\u{2026}" } else { "Delete user" }}
        }
    }
}
