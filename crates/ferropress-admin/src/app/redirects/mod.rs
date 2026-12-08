//! The Redirects screen (`View::Redirects`, Administrator-only): every redirect as
//! "from → to" with its status, the ones a moved page made included; a form to add
//! one; one redirect's editor, with delete.
//!
//! A save is checked first with the same rules the server runs (`model::check`), so a
//! mistake shows under its field before anything is sent. The server stays the
//! authority (it also knows which paths the site and its content use), and its refusal
//! is shown under the field it names. A saved change reaches the public site through
//! the server's change feed, with no publish step.
//!
//! Design: `design/redirects-mockup.html`. Pure rules live in [`model`]; the markup in
//! [`view`].

mod model;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, Load, View, api, confirm};
use crate::api::{RedirectRow, Rejection, SaveError};
use model::RedirectForm;

pub(super) use view::redirects_view;

/// What the screen shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pane {
    List,
    /// Editing the redirect in `RedirectsScreen::editing`.
    Edit,
    New,
}

/// Which write is in flight (one at a time).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Busy {
    Idle,
    Saving,
    Deleting,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct RedirectsScreen {
    list: Signal<Vec<RedirectRow>>,
    load: Signal<Load>,
    pane: Signal<Pane>,
    /// The redirect being edited, as last read from the server.
    editing: Signal<Option<RedirectRow>>,
    form: Signal<RedirectForm>,
    busy: Signal<Busy>,
    /// The last refusal (the SPA's own check or the server's), naming its field
    /// when it has one.
    error: Signal<Option<Rejection>>,
    /// A one-line confirmation of the last write ("Saved.", …).
    done: Signal<String>,
    /// Bumped whenever the pane or the edited redirect changes, so a write or a
    /// read that lands after the user moved on touches nothing.
    generation: Signal<u64>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl RedirectsScreen {
    pub(super) fn new(view: Signal<View>, auth: AuthCtx) -> Self {
        RedirectsScreen {
            list: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            pane: Signal::new(Pane::List),
            editing: Signal::new(None),
            form: Signal::new(RedirectForm::default()),
            busy: Signal::new(Busy::Idle),
            error: Signal::new(None),
            done: Signal::new(String::new()),
            generation: Signal::new(0),
            view,
            auth,
        }
    }

    /// Show the list (fresh from the server).
    pub(super) fn open(self) {
        self.show(Pane::List);
        self.view.set(View::Redirects);
        self.reload();
    }

    /// Whether leaving now would drop typed edits.
    pub(super) fn is_dirty(self) -> bool {
        match self.pane.get() {
            Pane::List => false,
            Pane::New => model::is_dirty(&self.form.get(), None),
            Pane::Edit => self.editing.with(|e| {
                e.as_ref()
                    .is_some_and(|e| model::is_dirty(&self.form.get(), Some(e)))
            }),
        }
    }

    /// The leave guard (nav, back button): `false` means the user chose to stay.
    pub(super) fn may_leave(self) -> bool {
        !self.is_dirty() || confirm("Discard the changes you haven\u{2019}t saved?")
    }

    /// Back to the list, if the form may be left.
    fn back_to_list(self) {
        if self.may_leave() {
            self.show(Pane::List);
            self.reload();
        }
    }

    fn start_new(self) {
        self.show(Pane::New);
        self.form.set(RedirectForm::blank());
    }

    fn start_edit(self, row: RedirectRow) {
        self.show(Pane::Edit);
        self.form.set(RedirectForm::from_row(&row));
        self.editing.set(Some(row));
    }

    /// Apply one keystroke's edit (unless a write is in flight). The refusal shown
    /// is left alone while typing: changing a field's error rebuilds its input,
    /// which would take the caret away mid-word. See [`Self::committed`].
    fn edit(self, apply: impl FnOnce(&mut RedirectForm)) {
        if self.busy.get() == Busy::Idle {
            self.form.update(apply);
        }
    }

    /// The user finished editing `field` (focus left it, or Enter): check a refusal
    /// shown on that field again, so it clears once the field is right.
    ///
    /// Run after the event that committed it: clearing the error rebuilds the
    /// field's input, and Enter's submit must still reach the input it was
    /// pressed in. A save that has started by then owns the outcome.
    fn committed(self, field: &'static str) {
        spawn_local(async move {
            if self.busy.is_alive() && self.busy.get() == Busy::Idle {
                self.recheck(field);
            }
        });
    }

    fn recheck(self, field: &str) {
        let shown = self.error.get();
        let editing = self.editing_id();
        let now = self
            .list
            .with(|rows| model::after_commit(&shown, field, &self.form.get(), editing, rows));
        if now != shown {
            self.error.set(now);
        }
    }

    fn editing_id(self) -> Option<u64> {
        self.editing.with(|e| e.as_ref().map(|e| e.id))
    }

    /// Switch panes with a clean form.
    fn show(self, pane: Pane) {
        self.generation.update(|g| *g += 1);
        self.pane.set(pane);
        self.editing.set(None);
        self.busy.set(Busy::Idle);
        self.error.set(None);
        self.done.set(String::new());
    }

    /// Re-read the list. On the list pane its state shows; behind a form it only
    /// keeps the duplicate and loop checks current.
    fn reload(self) {
        if self.pane.get() == Pane::List {
            self.load.set(Load::Loading);
        }
        let generation = self.generation.get();
        spawn_local(async move {
            let result = api::list_redirects().await;
            if !self.list.is_alive() || self.generation.get() != generation {
                return;
            }
            match result {
                Ok(rows) => {
                    self.list.set(rows);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.load.set(Load::Error);
                    if self.pane.get() == Pane::List {
                        self.error.set(Some(Rejection {
                            message: e,
                            field: None,
                        }));
                    }
                }
            }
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

    /// Show a refusal (the session-ended case was handled by `landed`).
    fn refused(self, error: SaveError) {
        if let SaveError::Rejected(r) = error {
            self.error.set(Some(r));
        }
    }

    /// Check the form, then create the redirect or save the edited one.
    fn save(self) {
        if self.busy.get() != Busy::Idle {
            return;
        }
        let editing = self.editing.get();
        if self.pane.get() == Pane::Edit && editing.is_none() {
            return;
        }
        let checked = self
            .list
            .with(|rows| model::check(&self.form.get(), editing.as_ref().map(|e| e.id), rows));
        let body = match checked {
            Ok(body) => body,
            Err(r) => {
                self.done.set(String::new());
                self.error.set(Some(r));
                return;
            }
        };
        let Some(generation) = self.begin(Busy::Saving) else {
            return;
        };
        spawn_local(async move {
            let result = match &editing {
                Some(row) => api::update_redirect(row.id, &body).await,
                None => api::create_redirect(&body).await,
            };
            if !self.landed(generation, &result) {
                return;
            }
            match (result, editing) {
                (Ok(row), None) => {
                    self.show(Pane::List);
                    self.done.set(format!(
                        "Added the redirect from {}. It\u{2019}s live now.",
                        row.from_path
                    ));
                    self.reload();
                }
                (Ok(row), Some(_)) => {
                    self.form.set(RedirectForm::from_row(&row));
                    self.list.update(|rows| {
                        if let Some(r) = rows.iter_mut().find(|r| r.id == row.id) {
                            *r = row.clone();
                        }
                    });
                    self.editing.set(Some(row));
                    self.done.set("Saved. It\u{2019}s live now.".to_owned());
                }
                (Err(e), _) => {
                    self.refused(e);
                    // Another redirect may have been added or changed meanwhile.
                    self.reload();
                }
            }
        });
    }

    /// Delete the edited redirect, after the user confirms.
    fn delete(self) {
        let Some(row) = self.editing.get() else {
            return;
        };
        if !confirm(&format!(
            "Delete the redirect from {}? Visitors to it will get \u{201C}not found\u{201D} \
             unless something else is there. This can\u{2019}t be undone.",
            row.from_path
        )) {
            return;
        }
        let Some(generation) = self.begin(Busy::Deleting) else {
            return;
        };
        spawn_local(async move {
            let result = api::delete_redirect(row.id).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(()) => {
                    self.show(Pane::List);
                    self.done
                        .set(format!("Deleted the redirect from {}.", row.from_path));
                    self.reload();
                }
                Err(e) => self.refused(e),
            }
        });
    }
}
