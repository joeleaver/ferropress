//! The Profile screen (`View::Profile`, every role): change your own display name
//! and password, and manage your API tokens (the [`super::api_tokens`] section).
//! Opened from your name in the top bar.
//!
//! A password change asks for the current password (the server checks it), keeps
//! this browser signed in (the server sets a fresh session cookie) and signs out
//! every other session.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::api_tokens::tokens_section;
use super::users_model::{field_error, general_error};
use super::{AuthCtx, View, api, confirm};
use crate::api::{Rejection, SaveError, UserDto};

/// The client-side field for the repeated new password (never sent).
const CONFIRM_FIELD: &str = "confirm_password";

/// The fields the profile form shows, for placing a refusal.
const FIELDS: &[&str] = &[
    "display_name",
    "current_password",
    "new_password",
    CONFIRM_FIELD,
];

/// Which write is in flight.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Busy {
    Idle,
    Name,
    Password,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ProfileScreen {
    display_name: Signal<String>,
    current: Signal<String>,
    new: Signal<String>,
    repeat: Signal<String>,
    show: Signal<bool>,
    busy: Signal<Busy>,
    error: Signal<Option<Rejection>>,
    done: Signal<String>,
    me_user: Signal<Option<UserDto>>,
    /// Whether the API-tokens section is showing a new token's secret, which leaving
    /// would lose for good (the nav and the browser ask first).
    pub(super) secret_at_stake: Signal<bool>,
    view: Signal<View>,
    auth: AuthCtx,
}

/// A refusal of the repeated password, or `None` when the two match.
fn mismatch(new: &str, repeat: &str) -> Option<Rejection> {
    (new != repeat).then(|| Rejection {
        message: "The two new passwords don\u{2019}t match.".to_owned(),
        field: Some(CONFIRM_FIELD.to_owned()),
    })
}

impl ProfileScreen {
    pub(super) fn new(view: Signal<View>, me_user: Signal<Option<UserDto>>, auth: AuthCtx) -> Self {
        ProfileScreen {
            display_name: Signal::new(String::new()),
            current: Signal::new(String::new()),
            new: Signal::new(String::new()),
            repeat: Signal::new(String::new()),
            show: Signal::new(false),
            busy: Signal::new(Busy::Idle),
            error: Signal::new(None),
            done: Signal::new(String::new()),
            me_user,
            secret_at_stake: Signal::new(false),
            view,
            auth,
        }
    }

    /// Show the profile, filled from the signed-in user.
    pub(super) fn open(self) {
        let name = self
            .me_user
            .with(|u| u.as_ref().map(|u| u.display_name.clone()));
        self.display_name.set(name.unwrap_or_default());
        self.clear_passwords();
        self.busy.set(Busy::Idle);
        self.error.set(None);
        self.done.set(String::new());
        self.view.set(View::Profile);
    }

    fn clear_passwords(self) {
        self.current.set(String::new());
        self.new.set(String::new());
        self.repeat.set(String::new());
        self.show.set(false);
    }

    /// Whether the typed display name differs from the saved one: Save name is
    /// offered only then.
    fn name_changed(self) -> bool {
        let saved = self
            .me_user
            .with(|u| u.as_ref().map(|u| u.display_name.clone()))
            .unwrap_or_default();
        name_differs(&saved, &self.display_name.get())
    }

    /// Whether a password change has what it needs to be sent: the current
    /// password and a new one (the server checks the rest).
    fn password_ready(self) -> bool {
        !self.current.get().is_empty() && !self.new.get().is_empty()
    }

    /// Whether leaving would drop typed edits.
    fn is_dirty(self) -> bool {
        let saved = self
            .me_user
            .with(|u| u.as_ref().map(|u| u.display_name.clone()));
        saved.unwrap_or_default() != self.display_name.get()
            || !self.current.get().is_empty()
            || !self.new.get().is_empty()
    }

    /// The leave guard (nav): `false` means the user chose to stay.
    pub(super) fn may_leave(self) -> bool {
        if self.secret_at_stake.get()
            && !confirm(
                "Your new API token won\u{2019}t be shown again once you leave. Leave anyway?",
            )
        {
            return false;
        }
        !self.is_dirty() || confirm("Discard the changes you haven\u{2019}t saved?")
    }

    fn begin(self, busy: Busy) -> bool {
        if self.busy.get() != Busy::Idle {
            return false;
        }
        self.busy.set(busy);
        self.error.set(None);
        self.done.set(String::new());
        true
    }

    /// Whether a write may still touch the screen (it is still open, and the
    /// session didn't end).
    fn landed<T>(self, result: &Result<T, SaveError>) -> bool {
        if !self.busy.is_alive() {
            return false;
        }
        self.busy.set(Busy::Idle);
        if matches!(result, Err(SaveError::Unauthorized)) {
            self.auth.session_expired();
            return false;
        }
        self.view.get() == View::Profile
    }

    fn save_name(self) {
        if !self.begin(Busy::Name) {
            return;
        }
        let name = self.display_name.get();
        spawn_local(async move {
            let result = api::update_profile(&name).await;
            if !self.landed(&result) {
                return;
            }
            match result {
                Ok(user) => {
                    self.display_name.set(user.display_name.clone());
                    self.me_user.set(Some(user));
                    self.done.set("Display name saved.".to_owned());
                }
                Err(SaveError::Rejected(r)) => self.error.set(Some(r)),
                Err(SaveError::Unauthorized) => {}
            }
        });
    }

    fn change_password(self) {
        if let Some(r) = mismatch(&self.new.get(), &self.repeat.get()) {
            self.error.set(Some(r));
            return;
        }
        if !self.begin(Busy::Password) {
            return;
        }
        let (current, new) = (self.current.get(), self.new.get());
        spawn_local(async move {
            let result = api::change_password(&current, &new).await;
            if !self.landed(&result) {
                return;
            }
            match result {
                Ok(()) => {
                    self.clear_passwords();
                    self.done
                        .set("Password changed. Your other sessions are signed out.".to_owned());
                }
                Err(SaveError::Rejected(r)) => self.error.set(Some(r)),
                Err(SaveError::Unauthorized) => {}
            }
        });
    }
}

/// One password input bound to `value`, its refusal read from `field`.
#[component]
fn password_input(
    screen: ProfileScreen,
    value: Signal<String>,
    label: String,
    field: String,
    autocomplete: String,
) -> NodeHandle {
    let error = screen.error;
    rsx! {
        PasswordInput {
            label: label.clone(),
            autocomplete: autocomplete.clone(),
            error: {move || field_error(&error.get(), &field)},
            value_fn: move || value.get(),
            visible_fn: move || screen.show.get(),
            ontoggle: move || screen.show.update(|v| *v = !*v),
            oninput: move |v: String| value.set(v),
        }
    }
}

/// The whole Profile view.
#[component]
pub(super) fn profile_view(screen: ProfileScreen) -> NodeHandle {
    let ProfileScreen {
        display_name,
        busy,
        error,
        done,
        me_user,
        ..
    } = screen;
    let current = password_input(
        __scope,
        screen,
        screen.current,
        "Current password".to_owned(),
        "current_password".to_owned(),
        "current-password".to_owned(),
    );
    let new = password_input(
        __scope,
        screen,
        screen.new,
        "New password".to_owned(),
        "new_password".to_owned(),
        "new-password".to_owned(),
    );
    let repeat = password_input(
        __scope,
        screen,
        screen.repeat,
        "New password again".to_owned(),
        CONFIRM_FIELD.to_owned(),
        "new-password".to_owned(),
    );
    let tokens = tokens_section(__scope, screen.secret_at_stake, screen.auth);
    let name_input = rsx! {
        TextInput {
            label: "Display name",
            description: "Shown as the byline on your posts.",
            error: {move || field_error(&error.get(), "display_name")},
            value_fn: move || display_name.get(),
            oninput: move |v: String| display_name.set(v),
            onsubmit: move || screen.save_name(),
        }
    };
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Profile" }
                    span { class: "masthead__spacer" }
                }
            }
            div { class: "wrap formpage",
                p { class: "formpage__lede",
                    {move || me_user.with(|u| u.as_ref().map(|u| format!("{} \u{00B7} {}", u.username, api::role_label(&u.role)))).unwrap_or_default()}
                }
                if !done.get().is_empty() {
                    div { class: "galley__state", role: "status", {move || done.get()} }
                }
                if !general_error(&error.get(), FIELDS).is_empty() {
                    div { class: "galley__state err", role: "alert", {move || general_error(&error.get(), FIELDS)} }
                }
                section { class: "panel panel--lead",
                    h2 { class: "panel__title", "Name" }
                    div { class: "setrow",
                        div { class: "setrow__label", aria-hidden: "true", "Display name" }
                        div { class: "setrow__control", {name_input} }
                    }
                    div { class: "panel__actions",
                        button {
                            class: "btn btn--primary",
                            disabled: {move || busy.get() != Busy::Idle || !screen.name_changed()},
                            onclick: move || screen.save_name(),
                            {move || if busy.get() == Busy::Name { "Saving\u{2026}" } else { "Save name" }}
                        }
                    }
                }
                section { class: "panel",
                    h2 { class: "panel__title", "Password" }
                    div { class: "setrow",
                        div { class: "setrow__label", aria-hidden: "true", "Current password" }
                        div { class: "setrow__control", {current} }
                    }
                    div { class: "setrow",
                        div { class: "setrow__label", aria-hidden: "true", "New password" }
                        div { class: "setrow__control", {new} }
                    }
                    div { class: "setrow",
                        div { class: "setrow__label", aria-hidden: "true", "Again" }
                        div { class: "setrow__control", {repeat} }
                    }
                    p { class: "panel__note", "At least 8 characters. Your other sessions will be signed out." }
                    div { class: "panel__actions",
                        button {
                            class: "btn btn--ghost",
                            disabled: {move || busy.get() != Busy::Idle || !screen.password_ready()},
                            onclick: move || screen.change_password(),
                            {move || if busy.get() == Busy::Password { "Changing\u{2026}" } else { "Change password" }}
                        }
                    }
                }
                {tokens}
            }
        }
    }
}

/// Whether `typed` would change the saved display name (compared trimmed, as the
/// server stores it).
fn name_differs(saved: &str, typed: &str) -> bool {
    typed.trim() != saved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_change_of_name_is_saved() {
        assert!(!name_differs("Ann", "Ann"));
        assert!(!name_differs("Ann", "  Ann "), "the server trims");
        assert!(name_differs("Ann", "Anne"));
        assert!(name_differs("Ann", ""));
    }

    #[test]
    fn the_repeated_password_must_match_and_names_its_own_field() {
        assert_eq!(mismatch("abcdefgh", "abcdefgh"), None);
        let refusal = mismatch("abcdefgh", "abcdefgx").unwrap();
        assert_eq!(refusal.field.as_deref(), Some(CONFIRM_FIELD));
        assert!(FIELDS.contains(&CONFIRM_FIELD));
    }
}
