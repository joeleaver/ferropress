//! The Site files screen (`View::SiteFiles`, Administrator-only): every file served as
//! uploaded at a path of its own (a standalone page such as `/tool.html`, its script,
//! `/.well-known/security.txt`), with its type, size and last change; an upload form
//! (the path defaults to the file's own name at the root); one file's page, to replace
//! its contents or delete it.
//!
//! An upload is checked first with the same path and size rules the server runs
//! (`model::check`), so a mistake shows under its field before anything is sent. A path
//! that already holds a file is refused until the user ticks "Replace". The server stays
//! the authority (it also knows which paths the site, its content, its redirects and its
//! old media paths hold), and its refusal is shown under the field it names. A write
//! reaches the public site through the server's change feed, with no publish step.
//!
//! Design: `design/site-files-mockup.html`. Pure rules live in [`model`]; the markup in
//! [`view`].

mod model;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::media_upload::open_file_picker;
use super::{AuthCtx, Load, View, api, confirm};
use crate::api::{Rejection, SaveError, SiteFileRow};

pub(super) use view::site_files_view;

/// What the screen shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pane {
    List,
    /// The upload form.
    Upload,
    /// The file in `SiteFilesScreen::managing`: its facts, replace and delete.
    Manage,
}

/// Which write is in flight (one at a time).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Busy {
    Idle,
    Uploading,
    Deleting,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct SiteFilesScreen {
    list: Signal<Vec<SiteFileRow>>,
    load: Signal<Load>,
    pane: Signal<Pane>,
    /// The file being managed, as last read from the server.
    managing: Signal<Option<SiteFileRow>>,
    /// The upload form: the picked file, the address typed (or defaulted from the
    /// file's name), whether that was typed, and whether to replace a file there.
    picked: Signal<Option<web_sys::File>>,
    path: Signal<String>,
    path_typed: Signal<bool>,
    replace: Signal<bool>,
    busy: Signal<Busy>,
    /// The last refusal (the SPA's own check or the server's), naming its field when it
    /// has one.
    error: Signal<Option<Rejection>>,
    /// A one-line confirmation of the last write ("Uploaded …", …).
    done: Signal<String>,
    /// Bumped whenever the pane changes, so a write or a read that lands after the user
    /// moved on touches nothing.
    generation: Signal<u64>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl SiteFilesScreen {
    pub(super) fn new(view: Signal<View>, auth: AuthCtx) -> Self {
        SiteFilesScreen {
            list: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            pane: Signal::new(Pane::List),
            managing: Signal::new(None),
            picked: Signal::new(None),
            path: Signal::new(String::new()),
            path_typed: Signal::new(false),
            replace: Signal::new(false),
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
        self.view.set(View::SiteFiles);
        self.reload();
    }

    /// Whether leaving now would drop a picked file or a typed address.
    pub(super) fn is_dirty(self) -> bool {
        self.pane.get() == Pane::Upload
            && (self.picked.with(Option::is_some) || self.path_typed.get())
    }

    /// The leave guard (nav, back button): `false` means the user chose to stay.
    pub(super) fn may_leave(self) -> bool {
        !self.is_dirty() || confirm("Discard the upload you haven\u{2019}t finished?")
    }

    /// Back to the list, if the form may be left.
    fn back_to_list(self) {
        if self.may_leave() {
            self.show(Pane::List);
            self.reload();
        }
    }

    fn start_upload(self) {
        self.show(Pane::Upload);
    }

    fn start_manage(self, row: SiteFileRow) {
        self.show(Pane::Manage);
        self.managing.set(Some(row));
    }

    /// Switch panes with a clean form.
    fn show(self, pane: Pane) {
        self.generation.update(|g| *g += 1);
        self.pane.set(pane);
        self.managing.set(None);
        self.picked.set(None);
        self.path.set(String::new());
        self.path_typed.set(false);
        self.replace.set(false);
        self.busy.set(Busy::Idle);
        self.error.set(None);
        self.done.set(String::new());
    }

    /// Open the file picker (from a click) for the upload form. Until an address is
    /// typed, the address follows the picked file's name.
    fn pick(self) {
        open_file_picker("", false, move |files| {
            let Some(file) = files.into_iter().next() else {
                return;
            };
            if !self.picked.is_alive() || self.pane.get() != Pane::Upload {
                return;
            }
            if !self.path_typed.get() {
                self.path.set(model::default_path(&file.name()));
            }
            self.picked.set(Some(file));
            self.clear_error_on(model::FIELDS[1]);
        });
    }

    /// The user typed an address.
    fn type_path(self, value: String) {
        if self.busy.get() == Busy::Idle {
            self.path.set(value);
            self.path_typed.set(true);
        }
    }

    /// Drop a refusal shown on `field` once the user has changed that field.
    fn clear_error_on(self, field: &str) {
        let on_field = self
            .error
            .with(|e| e.as_ref().and_then(|e| e.field.as_deref()) == Some(field));
        if on_field {
            self.error.set(None);
        }
    }

    /// Re-read the list. On the list pane its state shows; behind the form it only keeps
    /// the "already a file there" check current.
    fn reload(self) {
        if self.pane.get() == Pane::List {
            self.load.set(Load::Loading);
        }
        let generation = self.generation.get();
        spawn_local(async move {
            let result = api::list_site_files().await;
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

    /// Start a write: refuse while another is in flight, clear the last outcome, and
    /// return the generation to check when it lands.
    fn begin(self, busy: Busy) -> Option<u64> {
        if self.busy.get() != Busy::Idle {
            return None;
        }
        self.busy.set(busy);
        self.error.set(None);
        self.done.set(String::new());
        Some(self.generation.get())
    }

    /// Whether a write started at `generation` may still touch the screen. A session
    /// that ended is handled here too.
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

    /// Check the upload form, then send it.
    fn upload(self) {
        if self.busy.get() != Busy::Idle {
            return;
        }
        let file = self.picked.get();
        let checked = self.list.with(|rows| {
            model::check(
                &self.path.get(),
                file.as_ref().map(|f| f.size() as u64),
                self.replace.get(),
                rows,
            )
        });
        let (path, file) = match (checked, file) {
            (Ok(path), Some(file)) => (path, file),
            (Err(r), _) => {
                self.error.set(Some(r));
                return;
            }
            (Ok(_), None) => return,
        };
        let replace = self.replace.get();
        let Some(generation) = self.begin(Busy::Uploading) else {
            return;
        };
        spawn_local(async move {
            let result = api::upload_site_file(&file, &path, replace).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(row) => {
                    self.show(Pane::List);
                    self.done.set(format!(
                        "Uploaded {}. It\u{2019}s live at that address now.",
                        row.path
                    ));
                    self.reload();
                }
                Err(e) => {
                    self.refused(e);
                    // A file may have been uploaded or deleted meanwhile.
                    self.reload();
                }
            }
        });
    }

    /// Pick a file (from a click) and put it in the managed file's place, after the user
    /// confirms.
    fn replace_managed(self) {
        let Some(row) = self.managing.get() else {
            return;
        };
        if self.busy.get() != Busy::Idle {
            return;
        }
        open_file_picker("", false, move |files| {
            let Some(file) = files.into_iter().next() else {
                return;
            };
            if !self.managing.is_alive()
                || self.managing.with(|m| m.as_ref().map(|m| m.id)) != Some(row.id)
            {
                return;
            }
            if !confirm(&format!(
                "Replace {} with {}? Visitors get the new file at once. This can\u{2019}t be undone.",
                row.path,
                file.name()
            )) {
                return;
            }
            let Some(generation) = self.begin(Busy::Uploading) else {
                return;
            };
            spawn_local(async move {
                let result = api::upload_site_file(&file, &row.path, true).await;
                if !self.landed(generation, &result) {
                    return;
                }
                match result {
                    Ok(row) => {
                        self.managing.set(Some(row));
                        self.done
                            .set("Replaced. Visitors get the new file now.".to_owned());
                    }
                    Err(e) => self.refused(e),
                }
            });
        });
    }

    /// Delete the managed file, after the user confirms.
    fn delete(self) {
        let Some(row) = self.managing.get() else {
            return;
        };
        if !confirm(&format!(
            "Delete {}? Visitors to it will get \u{201C}not found\u{201D}, and the address is \
             free for a post or page. This can\u{2019}t be undone.",
            row.path
        )) {
            return;
        }
        let Some(generation) = self.begin(Busy::Deleting) else {
            return;
        };
        spawn_local(async move {
            let result = api::delete_site_file(row.id).await;
            if !self.landed(generation, &result) {
                return;
            }
            match result {
                Ok(()) => {
                    self.show(Pane::List);
                    self.done.set(format!("Deleted {}.", row.path));
                    self.reload();
                }
                Err(e) => self.refused(e),
            }
        });
    }
}
