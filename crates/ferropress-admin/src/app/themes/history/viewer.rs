//! The files as of one revision, read-only: its tree beside a read-only
//! `CodeEditor`. "Copy to draft" puts the open file's content at that revision
//! (an image's or a font's bytes too) into the draft, starting one if there is
//! none.

use rinch::prelude::*;
use rinch_code_editor::{CodeEditor, EditorDocument, EditorHandle};
use wasm_bindgen_futures::spawn_local;

use super::super::diff_view::size_text;
use super::super::files::language_for;
use super::super::timeline;
use super::HistoryState;
use crate::api;
use crate::api::themes::{self as themes_api, At, FileWrite, Rev, WriteFiles};

/// The revision being viewed.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct Viewer {
    rev: Rev,
    files: Vec<String>,
    /// The open file.
    path: Option<String>,
    /// The open file's text, once read (`None` while reading or for a
    /// non-text file).
    text: Option<String>,
    /// Why the open file shows no text (not text, or it didn't load).
    note: Option<String>,
    /// The write that puts the open file, as of the revision, into the draft
    /// (an image or a font as base64), once read.
    copy: Option<FileWrite>,
}

impl HistoryState {
    /// View revision `n`'s files, opening `path` (else its first file).
    pub(super) fn open_viewer(self, n: u64, path: Option<String>) {
        self.comparison.set(None);
        self.picked.set(Vec::new());
        self.notice.set(String::new());
        // A fresh editor for this viewing: it mounts with the first file read.
        self.view_doc.set(None);
        self.view_handle.set(EditorHandle::new());
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = themes_api::get_revision(&id, n).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(detail) => {
                    let mut files: Vec<String> = detail.files.into_iter().map(|f| f.path).collect();
                    files.sort();
                    let first = path.or_else(|| files.first().cloned());
                    self.viewer.set(Some(Viewer {
                        rev: detail.rev,
                        files,
                        path: None,
                        text: None,
                        note: None,
                        copy: None,
                    }));
                    if let Some(first) = first {
                        self.view_file(first);
                    }
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                }
            }
        });
    }

    /// Open `path` in the viewer, as of the viewed revision.
    fn view_file(self, path: String) {
        let Some(n) = self.viewer.with(|v| v.as_ref().map(|v| v.rev.number)) else {
            return;
        };
        self.viewer.update(|v| {
            if let Some(v) = v {
                v.path = Some(path.clone());
                v.text = None;
                v.note = None;
                v.copy = None;
            }
        });
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = themes_api::read_file(&id, &path, At::Revision(n)).await;
            if !self.ctx.current(generation)
                || self
                    .viewer
                    .with(|v| v.as_ref().and_then(|v| v.path.clone()))
                    != Some(path.clone())
            {
                return;
            }
            let (text, note, copy) = match result {
                Ok(file) if file.is_text() => {
                    let copy = FileWrite::text(path.clone(), file.content.clone());
                    (Some(file.content), None, Some(copy))
                }
                Ok(file) => (
                    None,
                    Some(format!(
                        "{path} isn\u{2019}t a text file ({}). Copy to draft puts it in the draft as it was.",
                        size_text(file.size)
                    )),
                    Some(file.write_back(path.clone())),
                ),
                Err(e) => match self.ctx.failed(&e) {
                    Some(message) => (
                        None,
                        Some(format!("{path} didn\u{2019}t open: {message}")),
                        None,
                    ),
                    None => return,
                },
            };
            if let Some(text) = &text {
                let doc = EditorDocument::new(text, language_for(&path).unwrap_or_default());
                self.view_doc.set(Some(doc.clone()));
                self.view_handle.get().set_document(&doc);
            }
            self.viewer.update(|v| {
                if let Some(v) = v {
                    v.text = text;
                    v.note = note;
                    v.copy = copy;
                }
            });
        });
    }

    /// Put the open file's content at the viewed revision into the draft.
    fn copy_to_draft(self) {
        let Some((n, path, write)) = self.viewer.with(|v| {
            let v = v.as_ref()?;
            Some((v.rev.number, v.path.clone()?, v.copy.clone()?))
        }) else {
            return;
        };
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let summary = match self.ctx.fetch_summary(&id).await {
                Ok(s) => s,
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                    return;
                }
            };
            let body = WriteFiles {
                draft_version: summary.draft.as_ref().map_or(0, |d| d.version),
                files: vec![write],
            };
            let result = themes_api::write_files(&id, &body).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(_) => self.done.set(format!(
                    "Copied {path} as of r{n} into the draft. Nothing goes live until the draft is published."
                )),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                }
            }
        });
    }
}

/// The viewer, while one is open.
#[component]
pub(super) fn viewer_panel(state: HistoryState) -> NodeHandle {
    let HistoryState {
        viewer,
        view_doc,
        view_handle,
        ctx,
        ..
    } = state;
    let strip = move || {
        viewer.with(|v| {
            v.as_ref().map(|v| {
                let (who, _) = timeline::who(&v.rev);
                format!(
                    " \u{00B7} read-only \u{00B7} {}, {who}: \u{201C}{}\u{201D}",
                    api::fmt_relative(Some(v.rev.created_at)),
                    v.rev.message
                )
            })
        })
    };
    let number = move || viewer.with(|v| v.as_ref().map_or(0, |v| v.rev.number));
    let read_only = Signal::new(true);
    rsx! {
        div {
            if viewer.with(Option::is_some) {
                div { class: "panel ro-view", style: "padding:0;overflow:hidden;margin-bottom:1rem",
                    div { class: "ro-strip",
                        span { b { {move || format!("Viewing r{}", number())} } {move || strip().unwrap_or_default()} }
                        span { class: "ed__spacer" }
                        if state.access().viewer_writes() {
                            button { class: "btn btn--ghost btn--sm", r#type: "button",
                                title: "Puts this file\u{2019}s content at this revision into the draft",
                                disabled: {move || viewer.with(|v| v.as_ref().is_none_or(|v| v.copy.is_none()))},
                                onclick: move || state.copy_to_draft(),
                                "Copy to draft"
                            }
                        }
                        if state.access().compares_with_live(state.live()) {
                            button { class: "btn btn--ghost btn--sm", r#type: "button",
                                onclick: move || state.compare(At::Revision(number()).into(), At::Live.into()),
                                "Compare with live"
                            }
                        }
                        if state.access().viewer_writes() {
                            button { class: "btn btn--ghost btn--sm", r#type: "button",
                                onclick: move || {
                                    if let Some(rev) = viewer.with(|v| v.as_ref().map(|v| v.rev.clone())) {
                                        state.open_revert(rev);
                                    }
                                },
                                "Revert to this"
                            }
                        }
                        button { class: "btn btn--quiet btn--sm", r#type: "button",
                            onclick: move || viewer.set(None),
                            "Close"
                        }
                    }
                    div { class: "ed",
                        aside { class: "ed__side", aria-label: "Files at this revision",
                            ul { class: "tree",
                                for path in viewer.with(|v| v.as_ref().map(|v| v.files.clone()).unwrap_or_default()) {
                                    li { key: path.clone(),
                                        {viewer_item(__scope, state, path.clone())}
                                    }
                                }
                            }
                        }
                        div { class: "ed__main",
                            div { class: "tabs",
                                span { class: "tab is-active",
                                    {move || viewer.with(|v| v.as_ref().and_then(|v| v.path.as_ref().map(|p| format!("{p} @ r{}", v.rev.number)))).unwrap_or_default()}
                                }
                            }
                            div { class: "code code--ro", aria-readonly: "true",
                                if let Some(note) = viewer.with(|v| v.as_ref().and_then(|v| v.note.clone())) {
                                    p { class: "code__note", {note} }
                                } else if let Some(doc) = view_doc.get() {
                                    div { class: "code__fill",
                                        CodeEditor {
                                            text: String::new(),
                                            language: String::new(),
                                            document: doc.clone(),
                                            handle: view_handle.get(),
                                            read_only: read_only,
                                            theme: ctx.scheme,
                                        }
                                    }
                                } else {
                                    p { class: "code__note", "Reading the file\u{2026}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One file in the viewer's tree.
#[component]
fn viewer_item(state: HistoryState, path: String) -> NodeHandle {
    let viewer = state.viewer;
    let (current, target) = (path.clone(), path.clone());
    rsx! {
        button {
            class: {move || if viewer.with(|v| v.as_ref().and_then(|v| v.path.as_deref()) == Some(current.as_str())) { "tree__item is-open" } else { "tree__item" }},
            r#type: "button",
            onclick: move || state.view_file(target.clone()),
            span { {path.clone()} }
        }
    }
}
