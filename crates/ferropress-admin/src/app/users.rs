//! The Users screen (`View::Users`, Administrator-only): the account list, and
//! one account's editor (display name, email, role, a new password, delete), or
//! the new-account form. The server enforces every rule; the screen shows them up
//! front (no role picker or delete for your own account) and marks the field a
//! refusal names.
//!
//! Deleting someone who authors posts or pages asks who gets them: the server
//! refuses the delete without an heir (see `ferropress-http`'s `admin/users`).
//!
//! The view is in `users_view`; the pure rules in `users_model`.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::users_model::{self, UserForm};
use super::{AuthCtx, Load, View, api, confirm};
use crate::api::{Rejection, SaveError, UserDto, UserRow};

/// What the screen shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Pane {
    List,
    /// Editing the account in `UsersScreen::editing`.
    Edit,
    New,
}

/// Which write is in flight (one at a time).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Busy {
    Idle,
    Saving,
    SettingPassword,
    Deleting,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct UsersScreen {
    pub(super) list: Signal<Vec<UserRow>>,
    pub(super) load: Signal<Load>,
    pub(super) pane: Signal<Pane>,
    /// The account being edited, as last read from the server.
    pub(super) editing: Signal<Option<UserRow>>,
    pub(super) form: Signal<UserForm>,
    /// The new account's password, or a new password for the edited account.
    pub(super) password: Signal<String>,
    pub(super) show_password: Signal<bool>,
    /// Who gets the edited account's content if it is deleted.
    pub(super) heir: Signal<Option<u64>>,
    pub(super) busy: Signal<Busy>,
    /// The last refusal, naming its field when it has one.
    pub(super) error: Signal<Option<Rejection>>,
    /// A one-line confirmation of the last write ("Saved.", …).
    pub(super) done: Signal<String>,
    /// Bumped whenever the pane or the edited account changes, so a write that
    /// lands after the user moved on touches nothing.
    generation: Signal<u64>,
    pub(super) me_user: Signal<Option<UserDto>>,
    pub(super) view: Signal<View>,
    pub(super) auth: AuthCtx,
}

impl UsersScreen {
    pub(super) fn new(view: Signal<View>, me_user: Signal<Option<UserDto>>, auth: AuthCtx) -> Self {
        UsersScreen {
            list: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            pane: Signal::new(Pane::List),
            editing: Signal::new(None),
            form: Signal::new(UserForm::default()),
            password: Signal::new(String::new()),
            show_password: Signal::new(false),
            heir: Signal::new(None),
            busy: Signal::new(Busy::Idle),
            error: Signal::new(None),
            done: Signal::new(String::new()),
            generation: Signal::new(0),
            me_user,
            view,
            auth,
        }
    }

    /// Show the list (fresh from the server).
    pub(super) fn open(self) {
        self.show(Pane::List);
        self.view.set(View::Users);
        self.reload();
    }

    /// Whether the account being edited is the signed-in user's own.
    pub(super) fn editing_self(self) -> bool {
        let me = self.me_user.with(|u| u.as_ref().map(|u| u.id));
        me.is_some() && self.editing.with(|e| e.as_ref().map(|e| e.id)) == me
    }

    /// Whether the edited account's fields differ from what the server has: Save
    /// is offered only then (a new password is set with its own button).
    pub(super) fn has_changes(self) -> bool {
        self.editing
            .with(|e| {
                e.as_ref()
                    .map(|e| !users_model::changes(e, &self.form.get()).is_empty())
            })
            .unwrap_or(false)
    }

    /// Whether leaving now would drop typed edits.
    pub(super) fn is_dirty(self) -> bool {
        match self.pane.get() {
            Pane::List => false,
            Pane::New => users_model::new_form_touched(&self.form.get(), &self.password.get()),
            Pane::Edit => self.has_changes() || !self.password.get().is_empty(),
        }
    }

    /// The leave guard (nav, back button): `false` means the user chose to stay.
    pub(super) fn may_leave(self) -> bool {
        !self.is_dirty() || confirm("Discard the changes you haven\u{2019}t saved?")
    }

    /// Back to the list, if the editor may be left.
    pub(super) fn back_to_list(self) {
        if self.may_leave() {
            self.show(Pane::List);
            self.reload();
        }
    }

    pub(super) fn start_new(self) {
        self.show(Pane::New);
        self.form.set(UserForm::blank());
    }

    pub(super) fn start_edit(self, row: UserRow) {
        self.show(Pane::Edit);
        self.form.set(UserForm::from_row(&row));
        self.editing.set(Some(row));
    }

    /// Switch panes with a clean form.
    fn show(self, pane: Pane) {
        self.generation.update(|g| *g += 1);
        self.pane.set(pane);
        self.editing.set(None);
        self.password.set(String::new());
        self.show_password.set(false);
        self.heir.set(None);
        self.busy.set(Busy::Idle);
        self.error.set(None);
        self.done.set(String::new());
    }

    /// Re-read the account list.
    fn reload(self) {
        self.load.set(Load::Loading);
        spawn_local(async move {
            let result = api::list_users().await;
            if !self.list.is_alive() {
                return;
            }
            match result {
                Ok(users) => {
                    self.list.set(users);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.load.set(Load::Error);
                    self.error.set(Some(Rejection {
                        message: e,
                        field: None,
                    }));
                }
            }
        });
    }

    /// Re-read the list and the edited account's row (its content counts), keeping
    /// the form as typed.
    fn refresh_editing(self, generation: u64, id: u64) {
        spawn_local(async move {
            let Ok(users) = api::list_users().await else {
                return;
            };
            if !self.list.is_alive() || self.generation.get() != generation {
                return;
            }
            if let Some(row) = users.iter().find(|u| u.id == id) {
                self.editing.set(Some(row.clone()));
            }
            self.list.set(users);
        });
    }

    /// Start a write: refuse while another is in flight, clear the last outcome,
    /// and return the generation to check when it lands.
    fn begin(self, busy: Busy) -> Option<u64> {
        if self.busy.get() != Busy::Idle {
            return None;
        }
        self.busy.set(busy);
        self.error.set(None);
        self.done.set(String::new());
        Some(self.generation.get())
    }

    /// Whether a write started at `generation` may still touch the screen. A
    /// session that ended is handled here too.
    fn landed<T>(self, generation: u64, result: &Result<T, SaveError>) -> bool {
        if !self.busy.is_alive() || self.generation.get() != generation {
            return false;
        }
        self.busy.set(Busy::Idle);
        if matches!(result, Err(SaveError::Unauthorized)) {
            self.auth.session_expired();
            return false;
        }
        true
    }

    fn refused(self, result: Result<(), SaveError>) {
        if let Err(SaveError::Rejected(r)) = result {
            self.error.set(Some(r));
        }
    }

    /// Create the account on the form, then show the list with it.
    pub(super) fn create(self) {
        let Some(generation) = self.begin(Busy::Saving) else {
            return;
        };
        let body = users_model::new_user(&self.form.get(), &self.password.get());
        spawn_local(async move {
            let result = api::create_user(&body).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(row) => {
                    self.show(Pane::List);
                    self.done
                        .set(format!("Added {}.", users_model::person_label(&row)));
                    self.reload();
                }
                Err(e) => self.refused(Err(e)),
            }
        });
    }

    /// Save the edited account's display name, email and role.
    pub(super) fn save(self) {
        let Some(original) = self.editing.get() else {
            return;
        };
        let changes = users_model::changes(&original, &self.form.get());
        if changes.is_empty() {
            self.done.set("Nothing to save.".to_owned());
            return;
        }
        let Some(generation) = self.begin(Busy::Saving) else {
            return;
        };
        spawn_local(async move {
            let result = api::update_user(original.id, &changes).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(row) => {
                    // Your own new display name shows in the nav at once.
                    if self.editing_self() {
                        self.me_user.update(|me| {
                            if let Some(me) = me {
                                me.display_name = row.display_name.clone();
                            }
                        });
                    }
                    self.form.set(UserForm::from_row(&row));
                    self.editing.set(Some(row));
                    self.done.set("Saved.".to_owned());
                }
                Err(e) => self.refused(Err(e)),
            }
        });
    }

    /// Give the edited account the typed password (it signs them out).
    pub(super) fn set_password(self) {
        let Some(user) = self.editing.get() else {
            return;
        };
        let Some(generation) = self.begin(Busy::SettingPassword) else {
            return;
        };
        let password = self.password.get();
        spawn_local(async move {
            let result = api::set_user_password(user.id, &password).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(()) => {
                    self.password.set(String::new());
                    let has_password = |row: &mut UserRow| {
                        if row.id == user.id {
                            row.password_set = true;
                        }
                    };
                    self.editing.update(|e| e.iter_mut().for_each(has_password));
                    self.list
                        .update(|rows| rows.iter_mut().for_each(has_password));
                    self.done.set(format!(
                        "Password set. {} is signed out everywhere.",
                        users_model::person_label(&user)
                    ));
                }
                Err(e) => self.refused(Err(e)),
            }
        });
    }

    /// Delete the edited account (giving its content to the chosen heir), after
    /// the user confirms.
    pub(super) fn delete(self) {
        let Some(user) = self.editing.get() else {
            return;
        };
        let heir = if user.authors_content() {
            match self.heir.get() {
                Some(heir) => Some(heir),
                None => return,
            }
        } else {
            None
        };
        let name = users_model::person_label(&user);
        let heir_name = heir.and_then(|h| {
            self.list
                .with(|l| l.iter().find(|u| u.id == h).map(users_model::person_label))
        });
        let question = match &heir_name {
            Some(heir_name) => format!(
                "Delete {name}? Their {} will belong to {heir_name}. This can\u{2019}t be undone.",
                users_model::content_summary(&user)
            ),
            None => format!("Delete {name}? This can\u{2019}t be undone."),
        };
        if !confirm(&question) {
            return;
        }
        let Some(generation) = self.begin(Busy::Deleting) else {
            return;
        };
        spawn_local(async move {
            let result = api::delete_user(user.id, heir).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(()) => {
                    self.show(Pane::List);
                    self.done.set(format!("Deleted {name}."));
                    self.reload();
                }
                Err(e) => {
                    // Refused for want of an heir: they authored something since
                    // the list was read. Re-read their counts so the heir picker
                    // appears.
                    if let SaveError::Rejected(r) = &e
                        && r.field.as_deref() == Some("reassign_to")
                    {
                        self.refresh_editing(generation, user.id);
                    }
                    self.refused(Err(e));
                }
            }
        });
    }
}
