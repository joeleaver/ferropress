//! The editor (`#themes/<id>/edit`): the theme's file tree, one tab per open
//! file over one rinch-ce `CodeEditor`, and the draft's actions.
//!
//! Each open text file has its own `EditorDocument` (its text, undo history,
//! caret and scroll); a tab click shows it with `EditorHandle::set_document`,
//! so switching never loses anything. What is typed is copied into [`Tabs`]
//! (plain data, tested there), and saved to the draft a moment after typing
//! stops ([`save`]): the first save starts the draft. Validate runs the gate;
//! Publish (after a passing validation of this draft) makes the next revision.
//!
//! An image or a font picked in the tree shows over the code area instead,
//! with Replace; Upload adds one ([`upload`], its rules in [`asset`]).
//!
//! Design: `docs/design/mockups/theme-editing/editor.html` and `assets.html`.
//! The rules are in [`model`]; the writes in [`save`]; the markup in [`view`]
//! and [`dialogs`].

mod asset;
mod dialogs;
mod model;
mod save;
mod upload;
mod view;

use rinch::prelude::*;
use rinch_code_editor::{EditorDocument, EditorHandle};
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::files::language_for;
use super::fit;
use super::fork::{ForkFrom, ForkState};
use super::shared::Ctx;
use super::tabs::Tabs;
use crate::api::themes::{self as api, At, FileEntry, Issue, ThemeSummary};
use asset::Asset;
use model::Source;
use upload::Picked;

pub(super) use view::{clock_at, editor_view};

/// The dialog over the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialog {
    None,
    Publish,
    Discard,
    NewFile,
    Upload,
}

/// The editor's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct EditorState {
    /// The theme this state belongs to (open tabs survive a visit to another
    /// screen of the same theme).
    theme: Signal<String>,
    files: Signal<Vec<FileEntry>>,
    load: Signal<Load>,
    error: Signal<String>,
    tabs: Signal<Tabs>,
    /// One document per open text tab.
    docs: Signal<Vec<(String, EditorDocument)>>,
    handle: Signal<EditorHandle>,
    /// A file that didn't open: its path and why.
    open_error: Signal<Option<(String, String)>>,
    /// The image or font picked in the tree, shown over the code area.
    asset: Signal<Option<Asset>>,
    /// The asset just replaced (its banner shows until another file opens).
    replaced: Signal<Option<asset::Replaced>>,
    /// The Upload dialog's folder and picked file.
    upload_folder: Signal<String>,
    picked: Signal<Option<Picked>>,
    /// The file picked in the tree (Delete acts on it).
    selected: Signal<Option<String>>,
    /// The draft's version (0: no draft yet).
    draft_version: Signal<u64>,
    saving: Signal<bool>,
    /// A save was asked for while one was in flight.
    save_again: Signal<bool>,
    /// Bumped on every edit; a save waits for typing to stop.
    edit_seq: Signal<u64>,
    /// When this page last saved (epoch ms).
    saved_at: Signal<Option<f64>>,
    /// A save found the draft changed by someone else (409).
    stale: Signal<bool>,
    /// The problems shown: the last validation's, or the last save's quick
    /// check before any validation.
    problems: Signal<Vec<Issue>>,
    /// Whether [`EditorState::problems`] came from a validation (not a quick
    /// check), and when it ran.
    validated_at: Signal<Option<f64>>,
    /// The draft version the last passing validation ran on.
    validated_ok: Signal<Option<u64>>,
    validating: Signal<bool>,
    dialog: Signal<Dialog>,
    publish_message: Signal<String>,
    /// The publish dialog's file list: the draft against live.
    publish_diff: Signal<Vec<api::FileDiff>>,
    busy: Signal<bool>,
    /// A refused action's message (in the open dialog, else over the code).
    action_error: Signal<String>,
    /// The revision this page just published.
    published: Signal<Option<u64>>,
    new_path: Signal<String>,
    /// Open the publish dialog once the draft has loaded (the conflicts
    /// screen hands its publish over to this one).
    publish_next: Signal<bool>,
    /// Where the editor starts on the page, so it can fill the window below.
    top: Signal<f64>,
    /// Bumped when another theme is opened. A write's answer is applied (and
    /// its in-flight flag cleared) while the same theme is open, even if the
    /// user is on another of its screens: the server did make the change.
    opened: Signal<u64>,
    /// Bumped each time a write's answer sets the draft version. A summary read
    /// asked for before then is older than that answer and mustn't undo it.
    written: Signal<u64>,
    /// The fork dialog, which a built-in theme's bar opens: the built-in is edited only
    /// as a copy.
    fork: ForkState,
    ctx: Ctx,
}

impl EditorState {
    pub(super) fn new(ctx: Ctx) -> Self {
        EditorState {
            theme: Signal::new(String::new()),
            files: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            error: Signal::new(String::new()),
            tabs: Signal::new(Tabs::default()),
            docs: Signal::new(Vec::new()),
            handle: Signal::new(EditorHandle::new()),
            open_error: Signal::new(None),
            asset: Signal::new(None),
            replaced: Signal::new(None),
            upload_folder: Signal::new(String::new()),
            picked: Signal::new(None),
            selected: Signal::new(None),
            draft_version: Signal::new(0),
            saving: Signal::new(false),
            save_again: Signal::new(false),
            edit_seq: Signal::new(0),
            saved_at: Signal::new(None),
            stale: Signal::new(false),
            problems: Signal::new(Vec::new()),
            validated_at: Signal::new(None),
            validated_ok: Signal::new(None),
            validating: Signal::new(false),
            dialog: Signal::new(Dialog::None),
            publish_message: Signal::new(String::new()),
            publish_diff: Signal::new(Vec::new()),
            busy: Signal::new(false),
            action_error: Signal::new(String::new()),
            published: Signal::new(None),
            top: fit::follow_top(fit::EDITOR),
            opened: Signal::new(0),
            written: Signal::new(0),
            new_path: Signal::new(String::new()),
            publish_next: Signal::new(false),
            fork: ForkState::new(ctx),
            ctx,
        }
    }

    /// Show theme `id`. Its open tabs are kept when it is the theme already
    /// open (back from its history, say); another theme starts empty.
    pub(super) fn open(self, id: String) {
        self.fork.close();
        if self.theme.get() != id {
            self.theme.set(id);
            // The other theme's writes still in flight answer into nothing now
            // (`still_open`), so nothing is left waiting on them.
            self.opened.update(|n| *n += 1);
            self.saving.set(false);
            self.save_again.set(false);
            self.validating.set(false);
            self.busy.set(false);
            self.set_tabs(|t| *t = Tabs::default());
            self.docs.set(Vec::new());
            self.handle.set(EditorHandle::new());
            self.selected.set(None);
            self.problems.set(Vec::new());
            self.validated_at.set(None);
            self.validated_ok.set(None);
            self.saved_at.set(None);
        }
        self.dialog.set(Dialog::None);
        self.action_error.set(String::new());
        self.published.set(None);
        self.open_error.set(None);
        self.asset.set(None);
        self.replaced.set(None);
        self.stale.set(false);
        self.load.set(Load::Loading);
        self.refresh(false);
    }

    /// Open the publish dialog the next time the editor has loaded.
    pub(super) fn publish_when_open(self) {
        self.publish_next.set(true);
    }

    /// The user chose to leave and lose what wasn't saved: drop it, so coming
    /// back reads the draft afresh, and cancel the save waiting for typing to
    /// stop.
    pub(in super::super) fn forget_typing(self) {
        self.theme.set(String::new());
        self.edit_seq.update(|n| *n += 1);
        self.ctx.unsaved.set(false);
    }

    /// Which theme opening this is, for a write to check against later.
    fn opening(self) -> u64 {
        self.opened.get()
    }

    /// Whether the theme open at `opening` is still the one open.
    fn still_open(self, opening: u64) -> bool {
        self.opened.is_alive() && self.opened.get() == opening
    }

    /// A write's answer moved the draft to `version`.
    fn took_write(self, version: u64) {
        self.written.update(|n| *n += 1);
        self.draft_version.set(version);
    }

    /// The theme's id.
    fn id(self) -> String {
        self.theme.get()
    }

    /// Where reads come from now.
    fn at(self) -> At {
        if self.draft_version.get() > 0 {
            At::Draft
        } else {
            At::Live
        }
    }

    /// Whether the theme can only be viewed here (a built-in theme).
    fn read_only(self) -> bool {
        self.ctx
            .summary
            .with(|s| s.as_ref().is_some_and(|s| s.kind == "built_in"))
    }

    /// Open the fork dialog on the built-in theme on screen, letting go of the keyboard
    /// first as [`open_dialog`](Self::open_dialog) does.
    fn fork_built_in(self) {
        rinch_code_editor::blur_all();
        self.fork
            .open(self.id(), self.ctx.theme_name(), ForkFrom::BuiltIn);
    }

    /// Open a dialog. Its fields need the keyboard, and the code editor keeps
    /// every key until it is told to let go (rinch has no focus model to tell
    /// it), so it is let go first.
    fn open_dialog(self, dialog: Dialog) {
        rinch_code_editor::blur_all();
        self.dialog.set(dialog);
    }

    /// Re-read the theme's summary, its files and every open tab's text.
    /// `replace` drops what was typed (after a discard or publish); otherwise
    /// typed text stays in its tab and is compared against the new text.
    fn refresh(self, replace: bool) {
        let id = self.id();
        let generation = self.ctx.now();
        let written = self.written.get();
        spawn_local(async move {
            let summary = match self.ctx.fetch_summary(&id).await {
                Ok(s) => s,
                Err(e) => return self.load_failed(generation, &e),
            };
            if !self.ctx.current(generation) {
                return;
            }
            self.take_summary(&summary, written);
            let at = self.at();
            match api::list_files(&id, at).await {
                Ok(files) if self.ctx.current(generation) => {
                    self.files.set(files);
                    self.load.set(Load::Ready);
                    fit::measure_soon(fit::EDITOR, self.top);
                    if self.publish_next.get() {
                        self.publish_next.set(false);
                        self.open_publish();
                    }
                }
                Ok(_) => return,
                Err(e) => return self.load_failed(generation, &e),
            }
            let open: Vec<String> = self
                .tabs
                .with(|t| t.open.iter().map(|t| t.path.clone()).collect());
            for path in open {
                let Ok(file) = api::read_file(&id, &path, at).await else {
                    continue;
                };
                if !self.ctx.current(generation) {
                    return;
                }
                if file.is_text() {
                    self.reload_tab(&path, file.content, replace);
                }
            }
            // The shown image or font may have changed too (a discard, say),
            // or be gone: a discarded upload no longer shows.
            let shown = self.asset.with(|a| a.as_ref().map(|a| a.path.clone()));
            if let Some(path) = shown {
                let read = api::read_file(&id, &path, at).await;
                let still_shown = self
                    .asset
                    .with(|a| a.as_ref().is_some_and(|a| a.path == path));
                if !self.ctx.current(generation) || !still_shown {
                    return;
                }
                match read {
                    Ok(file) => self.show_asset(path, file),
                    Err(e) if e.status == Some(404) => self.asset.set(None),
                    Err(_) => {}
                }
            }
        });
    }

    /// Take the theme's draft state from its summary, read after the write
    /// count was `written`. A write that answered since is newer than the
    /// summary, so the draft state stays as that write left it.
    fn take_summary(self, summary: &ThemeSummary, written: u64) {
        if self.written.get() != written {
            return;
        }
        let version = summary.draft.as_ref().map_or(0, |d| d.version);
        if model::source(summary) == Source::Live || version != self.draft_version.get() {
            // A validation of another draft version says nothing about this one.
            if self.validated_ok.get() != Some(version) {
                self.validated_ok.set(None);
            }
        }
        self.draft_version.set(version);
    }

    fn load_failed(self, generation: u64, error: &api::ThemeError) {
        if !self.ctx.current(generation) {
            return;
        }
        if let Some(message) = self.ctx.failed(error) {
            self.error.set(message);
            self.load.set(Load::Error);
        }
    }

    /// The text of open tab `path` was read again.
    fn reload_tab(self, path: &str, text: String, replace: bool) {
        let typed = self
            .tabs
            .with(|t| t.get(path).is_some_and(|t| t.is_dirty()));
        self.set_tabs(|t| {
            if replace {
                t.replace(path, text.clone());
            } else {
                t.reloaded(path, text.clone());
            }
        });
        if replace || !typed {
            self.replace_doc(path, &text);
        }
    }

    /// Give `path` a fresh document holding `text`, shown at once if its tab is.
    fn replace_doc(self, path: &str, text: &str) {
        let doc = EditorDocument::new(text, language_for(path).unwrap_or_default());
        self.docs
            .update(|docs| match docs.iter_mut().find(|(p, _)| p == path) {
                Some(slot) => slot.1 = doc.clone(),
                None => docs.push((path.to_owned(), doc.clone())),
            });
        if self.tabs.with(|t| t.active.as_deref() == Some(path)) {
            self.handle.get().set_document(&doc);
        }
    }

    fn doc(self, path: &str) -> Option<EditorDocument> {
        self.docs
            .with(|docs| docs.iter().find(|(p, _)| p == path).map(|(_, d)| d.clone()))
    }

    /// The document the editor mounts with: the shown tab's.
    fn active_doc(self) -> Option<EditorDocument> {
        let active = self.tabs.with(|t| t.active.clone())?;
        self.doc(&active)
    }

    /// Change the tabs, keeping the leave guard's flag in step.
    fn set_tabs(self, change: impl FnOnce(&mut Tabs)) {
        self.tabs.update(change);
        let dirty = self.tabs.with(Tabs::any_dirty);
        if self.ctx.unsaved.get() != dirty {
            self.ctx.unsaved.set(dirty);
        }
    }

    /// Open `path` from the tree: show its tab, or read it and add one. A
    /// non-text file shows over the code area ([`upload`]). `line` (1-based)
    /// puts the caret there.
    fn open_file(self, path: String, line: Option<usize>) {
        self.selected.set(Some(path.clone()));
        self.open_error.set(None);
        self.replaced.set(None);
        if self.tabs.with(|t| t.is_open(&path)) {
            self.show_tab(path, line);
            return;
        }
        let id = self.id();
        let at = self.at();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::read_file(&id, &path, at).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(file) if file.is_text() => {
                    let doc =
                        EditorDocument::new(&file.content, language_for(&path).unwrap_or_default());
                    self.docs.update(|d| d.push((path.clone(), doc)));
                    self.asset.set(None);
                    self.set_tabs(|t| t.open(&path, file.content));
                    self.show_tab(path, line);
                }
                Ok(file) => self.show_asset(path, file),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.open_error.set(Some((path, message)));
                    }
                }
            }
        });
    }

    /// Show open tab `path` in the editor, its caret on `line` if given.
    fn show_tab(self, path: String, line: Option<usize>) {
        self.asset.set(None);
        self.open_error.set(None);
        self.selected.set(Some(path.clone()));
        self.tabs.update(|t| t.active = Some(path.clone()));
        let handle = self.handle.get();
        if let Some(doc) = self.doc(&path) {
            handle.set_document(&doc);
        }
        if let Some(line) = line {
            // The editor mounts for the first tab after this handler returns;
            // place the caret once it has.
            spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(0).await;
                handle.set_cursor_at(line.saturating_sub(1), 0);
                handle.focus();
            });
        }
    }

    /// Close tab `path`. A tab with typing not yet saved asks first.
    fn close_tab(self, path: String) {
        let dirty = self
            .tabs
            .with(|t| t.get(&path).is_some_and(|t| t.is_dirty()));
        if dirty
            && !super::super::confirm(&format!(
                "Your last change to {path} isn\u{2019}t saved to the draft yet. Close it anyway?"
            ))
        {
            return;
        }
        self.drop_tab(&path);
    }

    /// Remove tab `path` and its document, showing its neighbour. With the last
    /// tab gone the editor unmounts; the next tab mounts a fresh one.
    fn drop_tab(self, path: &str) {
        self.set_tabs(|t| t.close(path));
        match self.active_doc() {
            Some(next) => self.handle.get().set_document(&next),
            None => self.handle.set(EditorHandle::new()),
        }
        self.docs.update(|d| d.retain(|(p, _)| p != path));
    }

    /// The editor's text changed (or its caret moved): copy it into the shown
    /// tab, and save once typing stops.
    fn edited(self) {
        let Some(active) = self.tabs.with(|t| t.active.clone()) else {
            return;
        };
        let text = self.handle.get().text();
        let changed = self
            .tabs
            .with(|t| t.get(&active).is_some_and(|t| t.text != text));
        if changed && !self.read_only() {
            self.set_tabs(|t| t.set_text(&active, text));
            self.schedule_save();
        }
    }
}
