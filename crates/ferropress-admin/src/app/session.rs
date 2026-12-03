//! The signed-in session: [`AuthCtx`], the bundle every guarded request carries
//! so a 401 routes back to login, and the role predicates and user labels the
//! nav and screens read. The role checks are display hints only; the server
//! enforces every capability.

use std::collections::HashMap;

use rinch::prelude::*;

use super::{View, VocabLoad, api};
use crate::api::UserDto;

/// The signals a guarded request needs to route back to login on a 401. `Signal` is
/// `Copy`, so this bundle is `Copy` too and threads through the async closures freely.
#[derive(Clone, Copy)]
pub(super) struct AuthCtx {
    pub(super) view: Signal<View>,
    pub(super) me_user: Signal<Option<UserDto>>,
    pub(super) login_error: Signal<String>,
    /// SF17: the SAME signal handles `TermsCtx::taxonomies`/`hierarchical_terms`
    /// hold — cleared on session end so a re-login always re-fetches (never a
    /// stale vocabulary from a prior session). Not the WHOLE `TermsCtx` (a
    /// circular type — `TermsCtx` itself carries an `AuthCtx`), just the two
    /// fields this needs.
    pub(super) vocab_taxonomies: Signal<Vec<api::TaxonomyDto>>,
    pub(super) vocab_hierarchical_terms: Signal<HashMap<String, Vec<api::TermDto>>>,
    /// `TermsCtx::vocab_load`/`vocab_gen`: reset alongside the two above, or
    /// `load_vocab`'s `Ready` guard would keep serving the emptied vocabulary
    /// to the next session (and the nav would lose its taxonomy entries).
    pub(super) vocab_load: Signal<VocabLoad>,
    pub(super) vocab_gen: Signal<u64>,
    /// The site time zone publish dates are shown and chosen in (from the session,
    /// refreshed by every loaded or saved entry); see [`publish_date`].
    pub(super) site_timezone: Signal<String>,
}

impl AuthCtx {
    /// A guarded endpoint returned 401 (expired / revoked session): forget the user,
    /// explain on the login screen, and route there — never a false "outage".
    pub(super) fn session_expired(self) {
        self.me_user.set(None);
        self.login_error
            .set("Your session ended \u{2014} please sign in again.".to_owned());
        self.view.set(View::Login);
        self.clear_vocab();
    }

    /// SF17: drop the shared taxonomy vocabulary — shared by `session_expired`
    /// (an implicit 401) and the explicit "Sign out" click, the two session-end
    /// paths. `load_vocab`'s own idempotency guard (`taxonomies.is_empty()`) is
    /// what makes this take effect: the NEXT sign-in's first post/posts-list
    /// visit re-fetches for real instead of silently reusing whatever the PRIOR
    /// session last saw.
    pub(super) fn clear_vocab(self) {
        self.vocab_taxonomies.set(Vec::new());
        self.vocab_hierarchical_terms.set(HashMap::new());
        // Not fetched any more, and a fetch still in flight from the ended
        // session must not land in the next one.
        self.vocab_load.set(VocabLoad::default());
        self.vocab_gen.update(|g| *g += 1);
    }
}

// The `Default` impls below exist ONLY to satisfy the rinch `#[component]` macro for
// PascalCase components (a lowercase `#[component]` fn has no props struct): it builds a
// component's props via `{ ..Default::default() }` (fully evaluated even when every field is
// overridden), so every prop TYPE must impl `Default`. `MenuLocationView` takes a `LocCtx` prop
// (which carries an `AuthCtx`), so both need it. Manual impls because `Signal<T>` has no `Default`
// (`#[derive(Default)]` can't be used); the default values are throwaway placeholders. `MenuCtx`
// itself is NOT a component prop (the row component `MenuRowView` takes discrete signals, and the
// location component takes `LocCtx`), so it needs no `Default` — F6.
impl Default for AuthCtx {
    fn default() -> Self {
        AuthCtx {
            view: Signal::new(View::Boot),
            me_user: Signal::new(None),
            login_error: Signal::new(String::new()),
            vocab_taxonomies: Signal::new(Vec::new()),
            vocab_hierarchical_terms: Signal::new(HashMap::new()),
            vocab_load: Signal::new(VocabLoad::default()),
            vocab_gen: Signal::new(0),
            site_timezone: Signal::new(String::new()),
        }
    }
}

/// Whether this user's role may upload and manage media (`UploadMedia`: Author+). A
/// display hint like [`is_admin`]; the server enforces the capability.
pub(super) fn can_upload_media(user: &Option<UserDto>) -> bool {
    matches!(
        user.as_ref().map(|u| u.role.as_str()),
        Some("author") | Some("editor") | Some("administrator")
    )
}

/// Whether the signed-in user is an Administrator — the only role that manages
/// settings. Decides whether to show the Settings nav; the server enforces
/// `ManageSettings` on the endpoints regardless.
pub(super) fn is_admin(user: &Option<UserDto>) -> bool {
    user.as_ref()
        .map(|u| u.role == "administrator")
        .unwrap_or(false)
}

/// Whether this user's role is Editor+ — grants BOTH `ManageMenus` and `ManageTerms`
/// (identical role sets server-side, ferropress_core::role), so Menus and Categories
/// share this ONE predicate rather than two role-string lists that could drift (Inc-3
/// design ruling Q1). A role-string check like [`is_admin`] — a display hint only;
/// the server enforces the capability authoritatively, so a stale/edge role just sees
/// a nav button that 403s.
pub(super) fn is_editor_plus(user: &Option<UserDto>) -> bool {
    matches!(
        user.as_ref().map(|u| u.role.as_str()),
        Some("editor") | Some("administrator")
    )
}

/// The masthead avatar letter — the display name's (or username's) first char.
pub(super) fn avatar_initial(user: &Option<UserDto>) -> String {
    user.as_ref()
        .and_then(|u| {
            u.display_name
                .chars()
                .next()
                .or_else(|| u.username.chars().next())
        })
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default()
}

/// The signed-in user's display name (falls back to the username).
pub(super) fn display_name(user: &Option<UserDto>) -> String {
    user.as_ref()
        .map(|u| {
            if u.display_name.is_empty() {
                u.username.clone()
            } else {
                u.display_name.clone()
            }
        })
        .unwrap_or_default()
}
