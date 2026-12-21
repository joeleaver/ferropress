//! The Users screen's view: the masthead, then the account list, one account's
//! editor, or the new-account form (see `users` for the state and the writes).

use rinch::prelude::*;

use super::Load;
use super::select_options::{opt_id, opt_value};
use super::users::{Busy, Pane, UsersScreen};
use super::users_model::{self, UserForm, field_error, general_error};
use crate::api::{self, UserRow};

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
        pane, busy, done, ..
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
                            Pane::Edit => screen
                                .editing
                                .with(|e| e.as_ref().map(users_model::person_name))
                                .unwrap_or_default(),
                        }}
                    }
                    span { class: "masthead__spacer" }
                    match pane.get() {
                        Pane::List => button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || screen.start_new(),
                            "Add user"
                        },
                        Pane::New => button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || busy.get() != Busy::Idle},
                            onclick: move || screen.create(),
                            {move || if busy.get() == Busy::Saving { "Adding\u{2026}" } else { "Add user" }}
                        },
                        // Offered only once a field differs from the account as saved.
                        Pane::Edit => button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || busy.get() != Busy::Idle || !screen.has_changes()},
                            onclick: move || screen.save(),
                            {move || if busy.get() == Busy::Saving { "Saving\u{2026}" } else { "Save changes" }}
                        },
                    }
                }
            }
            match pane.get() {
                Pane::List => div { class: "wrap",
                    if !done.get().is_empty() {
                        div { class: "galley__state", role: "status", {move || done.get()} }
                    }
                    {user_list(__scope, screen)}
                },
                Pane::New => div { class: "wrap formpage",
                    {new_user_form(__scope, screen)}
                },
                Pane::Edit => div { class: "wrap formpage",
                    p { class: "formpage__lede",
                        {move || screen.editing.with(|e| e.as_ref().map(users_model::account_lede)).unwrap_or_default()}
                    }
                    if !done.get().is_empty() {
                        div { class: "galley__state", role: "status", {move || done.get()} }
                    }
                    {user_editor(__scope, screen)}
                },
            }
        }
    }
}

/// One list row: the account, and the name it goes by.
#[derive(Clone, PartialEq)]
struct RowVm {
    user: UserRow,
    name: String,
}

impl RowVm {
    fn of(user: &UserRow) -> Self {
        RowVm {
            name: users_model::person_name(user),
            user: user.clone(),
        }
    }
}

/// The account list: one row per user; the name (or Edit) opens their editor.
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
            if matches!(load.get(), Load::Ready) {
                table { class: "table",
                    thead {
                        tr {
                            th { "Name" }
                            th { class: "t-wide", "Email" }
                            th { "Role" }
                            th { class: "t-wide", "Content" }
                            th { class: "t-actions", span { class: "sr-only", "Actions" } }
                        }
                    }
                    tbody {
                        for row in list.get().iter().map(RowVm::of) {
                            tr { key: row.user.id,
                                td {
                                    button {
                                        class: "t-title",
                                        onclick: { let user = row.user.clone(); move || screen.start_edit(user.clone()) },
                                        {row.name.clone()}
                                    }
                                    span { class: "t-slug", {row.user.username.clone()} }
                                }
                                td { class: "t-wide t-meta", {row.user.email.clone()} }
                                td { class: "t-meta",
                                    {api::role_label(&row.user.role)}
                                    // An account made over MCP has no password: it can't sign in.
                                    small {
                                        class: if row.user.password_set { "t-warn is-hidden" } else { "t-warn" },
                                        "No password yet"
                                    }
                                }
                                td { class: "t-wide t-meta", {users_model::content_cell(&row.user)} }
                                td { class: "t-actions",
                                    div { class: "t-row-actions",
                                        button {
                                            class: "btn btn--quiet",
                                            aria-label: format!("Edit {}", row.name),
                                            onclick: { let user = row.user.clone(); move || screen.start_edit(user.clone()) },
                                            "Edit"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                p { class: "tcount", {move || users_model::count_label(list.get().len())} }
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
        div { class: "panel panel--lead",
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
                        p { class: "setrow__value", {move || screen.form.with(|f| f.username.clone())} }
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
            if !new {
                div { class: "setrow",
                    div { class: "setrow__label", "Author address" }
                    div { class: "setrow__control",
                        p { class: "setrow__value",
                            {move || screen.form.with(|f| author_address(&f.author_slug))}
                        }
                        p { class: "setrow__help",
                            "Their posts are listed here when they have published any. Made from the display name; a rename keeps it, unless it is still made from the username."
                        }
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

/// The password input (a new account's, or a new one for the edited account), on
/// its own set line.
#[component]
fn password_row(screen: UsersScreen, label: String, description: String) -> NodeHandle {
    let error = screen.error;
    rsx! {
        div { class: "setrow",
            div { class: "setrow__label", aria-hidden: "true", {label.clone()} }
            div { class: "setrow__control",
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
    }
}

/// The new-account form.
#[component]
fn new_user_form(screen: UsersScreen) -> NodeHandle {
    let error = screen.error;
    let shown = ["username", "display_name", "email", "role", "password"];
    rsx! {
        div {
            if !general_error(&error.get(), &shown).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &shown)}
                }
            }
            {account_fields(__scope, screen, true)}
            div { class: "panel",
                {password_row(__scope, screen, "Password".to_owned(), "At least 8 characters. Share it with them privately.".to_owned())}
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
            section { class: "panel",
                h2 { class: "panel__title", "Password" }
                if own {
                    p { class: "panel__note",
                        "Change your own password from your profile (your name at the foot of the sidebar)."
                    }
                } else {
                    div {
                        if editing.with(|e| e.as_ref().is_some_and(|u| !u.password_set)) {
                            p { class: "panel__note",
                                "They have no password yet, so they can\u{2019}t sign in until you set one."
                            }
                        }
                        {password_row(__scope, screen, "New password".to_owned(), "Setting it signs them out everywhere.".to_owned())}
                        div { class: "panel__actions",
                            button {
                                class: "btn btn--ghost",
                                disabled: {move || busy.get() != Busy::Idle || screen.password.with(String::is_empty)},
                                onclick: move || screen.set_password(),
                                {move || if busy.get() == Busy::SettingPassword { "Setting\u{2026}" } else { "Set password" }}
                            }
                        }
                    }
                }
            }
            section { class: "panel",
                h2 { class: "panel__title", "Delete user" }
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
                                div { class: "setrow",
                                    div { class: "setrow__label", aria-hidden: "true", "Give their content to" }
                                    div { class: "setrow__control",
                                        Select {
                                            label: "Give their content to",
                                            placeholder: "Choose a user",
                                            data: {move || users_model::heir_options(&list.get(), id)},
                                            error: {move || field_error(&error.get(), "reassign_to")},
                                            value_fn: move || opt_value(heir.get()),
                                            onchange: move |v: String| heir.set(opt_id(&v)),
                                        }
                                    }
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
        div { class: "panel__actions",
            button {
                class: "btn btn--danger",
                disabled: {move || busy.get() != Busy::Idle || (needs_heir && heir.get().is_none())},
                onclick: move || screen.delete(),
                {move || if busy.get() == Busy::Deleting { "Deleting\u{2026}" } else { "Delete user" }}
            }
        }
    }
}

/// The author archive's address for `slug`, as the Users screen shows it.
fn author_address(slug: &str) -> String {
    if slug.is_empty() {
        "\u{2014}".to_owned()
    } else {
        format!("/author/{slug}")
    }
}
