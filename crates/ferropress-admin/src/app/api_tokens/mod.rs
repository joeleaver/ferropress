//! "Your API tokens", a section of the Profile screen (every role): list your tokens
//! (name, hint, created, last used), make one by name, revoke one after an inline
//! confirm. A token lets an MCP client act as you, with your role.
//!
//! **The secret is shown once.** The server returns a new token's secret only in the
//! create answer. It lives in [`TokensPanel::fresh`] until you dismiss the panel that
//! shows it, then it is dropped. The panel's state is created when the Profile view
//! mounts ([`tokens_section`]), so its signals belong to that view's scope: leaving
//! Profile by any path (the nav, a session that ended) disposes them, secret included.
//! While a secret is on screen or on its way (a create in flight), `secret_at_stake`
//! (owned by the Profile screen) makes the nav and the browser ask before leaving:
//! leaving then would lose it for good.
//!
//! Design: `design/api-tokens-mockup.html`. The markup is in [`view`]; the pure rules
//! in [`model`]. The "Connect Claude to your site" guide, shown in the one-time panel
//! with the new token filled in and later behind a disclosure, is [`connect_view`] (its
//! text built in [`connect`]; design: `design/connect-claude-mockup.html`).

mod connect;
mod connect_view;
mod model;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, Load, api, confirm, copy_text, focus_field};
use crate::api::{ApiTokenRow, Rejection, SaveError};

pub(super) use view::tokens_section;

/// Which write is in flight (one at a time).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Busy {
    Idle,
    Creating,
    /// Revoking the token with this id.
    Revoking(u64),
}

/// What the last Copy press did.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Copied {
    Not,
    Yes,
    Failed,
}

/// A token just made, while its one-time panel is up. Deliberately not `Debug`:
/// nothing may log the secret.
#[derive(Clone, PartialEq)]
struct Fresh {
    id: u64,
    name: String,
    secret: String,
}

/// The section's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
struct TokensPanel {
    list: Signal<Vec<ApiTokenRow>>,
    load: Signal<Load>,
    /// Why the list couldn't be read (shown when `load` is `Error`).
    load_error: Signal<String>,
    /// The new token's name, as typed.
    name: Signal<String>,
    busy: Signal<Busy>,
    /// The last refused write; a create's names the `name` field.
    error: Signal<Option<Rejection>>,
    /// A one-line confirmation of the last write.
    done: Signal<String>,
    /// The token whose row is asking "revoke?".
    confirming: Signal<Option<u64>>,
    /// The new token whose secret is on screen, until dismissed.
    fresh: Signal<Option<Fresh>>,
    copied: Signal<Copied>,
    /// Whether leaving now would lose a secret: one is on screen (`fresh`), or a
    /// create is in flight. Read by the Profile screen's leave guards.
    secret_at_stake: Signal<bool>,
    auth: AuthCtx,
}

impl TokensPanel {
    fn new(secret_at_stake: Signal<bool>, auth: AuthCtx) -> Self {
        secret_at_stake.set(false);
        TokensPanel {
            list: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            load_error: Signal::new(String::new()),
            name: Signal::new(String::new()),
            busy: Signal::new(Busy::Idle),
            error: Signal::new(None),
            done: Signal::new(String::new()),
            confirming: Signal::new(None),
            fresh: Signal::new(None),
            copied: Signal::new(Copied::Not),
            secret_at_stake,
            auth,
        }
    }

    /// Whether this view's state still exists (the Profile view may have been left
    /// while a request was out).
    fn alive(self) -> bool {
        self.busy.is_alive()
    }

    /// Read the list from the server.
    fn reload(self) {
        self.load.set(Load::Loading);
        spawn_local(async move {
            let result = api::list_tokens().await;
            if !self.alive() {
                return;
            }
            match result {
                Ok(rows) => {
                    self.list.set(rows);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(message)) => {
                    self.load_error.set(message);
                    self.load.set(Load::Error);
                }
            }
        });
    }

    /// Start a write: refuse while another is in flight, clear the last outcome.
    fn begin(self, busy: Busy) -> bool {
        if self.busy.get() != Busy::Idle {
            return false;
        }
        self.busy.set(busy);
        self.error.set(None);
        self.done.set(String::new());
        true
    }

    /// Whether a write may still touch the section. A session that ended is
    /// handled here too.
    fn landed<T>(self, result: &Result<T, SaveError>) -> bool {
        if !self.alive() {
            return false;
        }
        self.busy.set(Busy::Idle);
        if matches!(result, Err(SaveError::Unauthorized)) {
            self.auth.session_expired();
            return false;
        }
        true
    }

    /// Make a token with the typed name (checked first by the server's own rule).
    /// Refused while a new token's secret is still on screen: it must be dismissed
    /// first, so one is never replaced unseen.
    fn create(self) {
        if self.busy.get() != Busy::Idle {
            return;
        }
        if self.fresh.with(Option::is_some) {
            self.error.set(Some(Rejection {
                message: model::CLOSE_FIRST.to_owned(),
                field: None,
            }));
            return;
        }
        let name = match model::check_name(&self.name.get()) {
            Ok(name) => name,
            Err(refusal) => {
                self.done.set(String::new());
                self.error.set(Some(refusal));
                return;
            }
        };
        if !self.begin(Busy::Creating) {
            return;
        }
        // From here until the answer is read, leaving would lose the secret.
        self.secret_at_stake.set(true);
        spawn_local(async move {
            let result = api::create_token(&name).await;
            if !self.landed(&result) {
                return;
            }
            match result {
                Ok(created) => {
                    let row = created.token;
                    self.name.set(String::new());
                    self.confirming.set(None);
                    self.copied.set(Copied::Not);
                    self.fresh.set(Some(Fresh {
                        id: row.id,
                        name: row.name.clone(),
                        secret: created.secret,
                    }));
                    self.list.update(|rows| model::add_newest(rows, row));
                    // Keyboard and screen-reader users land on the panel's action.
                    focus_field(model::COPY_BUTTON_ID);
                }
                Err(SaveError::Rejected(refusal)) => {
                    self.secret_at_stake.set(false);
                    self.error.set(Some(refusal));
                }
                Err(SaveError::Unauthorized) => {}
            }
        });
    }

    /// Put the new token's secret on the clipboard.
    fn copy(self) {
        let Some(secret) = self.fresh.with(|f| f.as_ref().map(|f| f.secret.clone())) else {
            return;
        };
        spawn_local(async move {
            let ok = copy_text(&secret).await;
            if self.alive() && self.fresh.with(Option::is_some) {
                self.copied
                    .set(if ok { Copied::Yes } else { Copied::Failed });
            }
        });
    }

    /// Drop the new token's secret (asking first if it was never copied).
    fn dismiss(self) {
        if self.copied.get() != Copied::Yes
            && !confirm(
                "You haven\u{2019}t copied this token. Once you close this, it can\u{2019}t \
                 be shown again. Close it anyway?",
            )
        {
            return;
        }
        self.forget_secret();
    }

    fn forget_secret(self) {
        // "Close the panel first" no longer applies once it is closed.
        if self
            .error
            .with(|e| e.as_ref().is_some_and(|r| r.message == model::CLOSE_FIRST))
        {
            self.error.set(None);
        }
        self.fresh.set(None);
        self.copied.set(Copied::Not);
        self.secret_at_stake.set(false);
    }

    /// Ask, in `id`'s row, whether to revoke it.
    fn ask_revoke(self, id: u64) {
        if self.busy.get() == Busy::Idle {
            self.error.set(None);
            self.done.set(String::new());
            self.confirming.set(Some(id));
        }
    }

    fn keep(self) {
        if self.busy.get() == Busy::Idle {
            self.confirming.set(None);
        }
    }

    /// Revoke the token the row asked about.
    fn revoke(self, id: u64) {
        if self.confirming.get() != Some(id) {
            return;
        }
        let name = self.list.with(|rows| model::name_of(rows, id));
        if !self.begin(Busy::Revoking(id)) {
            return;
        }
        spawn_local(async move {
            let result = api::revoke_token(id).await;
            if !self.landed(&result) {
                return;
            }
            self.confirming.set(None);
            match result {
                Ok(()) => {
                    self.list.update(|rows| rows.retain(|r| r.id != id));
                    if self.fresh.with(|f| f.as_ref().is_some_and(|f| f.id == id)) {
                        // Its secret no longer works: nothing left to copy.
                        self.forget_secret();
                    }
                    self.done.set(model::revoked_message(&name));
                }
                Err(SaveError::Rejected(refusal)) => {
                    self.error.set(Some(refusal));
                    // It may already be gone (revoked elsewhere): show what is true.
                    self.reload();
                }
                Err(SaveError::Unauthorized) => {}
            }
        });
    }
}
