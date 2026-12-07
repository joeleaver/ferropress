//! The sign-in plate: username + password (rinch `TextInput` + `PasswordInput`) and
//! the "Sign in" button. Enter in either field signs in, as the button does.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::themes::ThemesScreen;
use super::{AuthCtx, EntityKind, Load, TermsCtx, View, api, load_posts, load_vocab};
use crate::api::PostSummary;

/// Why sign-in can't be sent yet, or `None` when both fields are filled.
pub(super) fn missing_credentials(username: &str, password: &str) -> Option<&'static str> {
    (username.trim().is_empty() || password.is_empty()).then_some("Enter a username and password.")
}

/// The login view's plate. `kind`, `posts` and `list_state` are the galley's, which a
/// successful sign-in lands on; `terms` is the taxonomy vocabulary the nav names.
#[component]
pub(super) fn login_plate(
    auth: AuthCtx,
    kind: Signal<EntityKind>,
    posts: Signal<Vec<PostSummary>>,
    list_state: Signal<Load>,
    terms: TermsCtx,
    themes: ThemesScreen,
) -> NodeHandle {
    let username = Signal::new(String::new());
    let password = Signal::new(String::new());
    let show_password = Signal::new(false);
    let signing_in = Signal::new(false);
    let login_error = auth.login_error;

    let sign_in = move || {
        if signing_in.get() {
            return;
        }
        let u = username.get();
        let p = password.get();
        if let Some(message) = missing_credentials(&u, &p) {
            login_error.set(message.to_owned());
            return;
        }
        login_error.set(String::new());
        signing_in.set(true);
        spawn_local(async move {
            match api::login(&u, &p).await {
                api::Auth::User(session) => {
                    auth.me_user.set(Some(session.user));
                    auth.site_timezone.set(session.timezone);
                    // Land on the Post galley; reset `kind` so a re-login after
                    // visiting Pages doesn't strand the user on a stale Pages surface
                    // (see the boot handler in `app`).
                    kind.set(EntityKind::Post);
                    load_posts(posts, list_state, auth);
                    load_vocab(terms, auth);
                    auth.view.set(View::List);
                    // Signed in at an address in the theme editor: open it.
                    themes.land();
                }
                api::Auth::Anonymous => {
                    login_error.set("That username and password don't match.".to_owned())
                }
                api::Auth::Error(e) => login_error.set(format!("Sign-in failed: {e}")),
            }
            signing_in.set(false);
        });
    };

    rsx! {
        div { class: "card",
            div { class: "field",
                TextInput {
                    label: "Username",
                    class: "field__mono",
                    placeholder: "jane",
                    autocomplete: "username",
                    spellcheck: false,
                    value_fn: move || username.get(),
                    oninput: move |v: String| username.set(v),
                    onsubmit: sign_in,
                }
            }
            div { class: "field",
                PasswordInput {
                    label: "Password",
                    placeholder: "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}",
                    autocomplete: "current-password",
                    value_fn: move || password.get(),
                    visible_fn: move || show_password.get(),
                    ontoggle: move || show_password.update(|v| *v = !*v),
                    oninput: move |v: String| password.set(v),
                    onsubmit: sign_in,
                }
            }
            if !login_error.get().is_empty() {
                p { class: "note", role: "alert", {move || login_error.get()} }
            }
            button {
                class: "btn btn--primary",
                onclick: sign_in,
                {move || if signing_in.get() { "Signing in\u{2026}" } else { "Sign in \u{2192}" }}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::missing_credentials;

    #[test]
    fn both_fields_are_needed_and_a_blank_username_counts_as_missing() {
        assert_eq!(missing_credentials("jane", "pw"), None);
        assert!(missing_credentials("   ", "pw").is_some());
        assert!(missing_credentials("jane", "").is_some());
        // A password is sent as typed: spaces are characters, not blanks.
        assert_eq!(missing_credentials("jane", "  "), None);
    }
}
