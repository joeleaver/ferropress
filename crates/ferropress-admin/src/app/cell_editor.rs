//! The cell editor (`design/revamp/layout-block.html`): a dialog over the writing
//! sheet holding a second rich-text editor over one layout cell's blocks.
//!
//! **Why a second editor.** rinch's node views draw only leaf nodes, so a layout
//! is one figure atom in the document and its cells can't be editable regions of
//! it. Its card ([`figure_card`](super::figure_card)'s layout card) opens the
//! cell here instead, with everything the sheet has: the formatting toolbar, the
//! block handle and its "+" menu, and the same figure cards, so a cell holds
//! images, galleries, spacers and layouts of its own, and a layout in a cell
//! opens its own cells in another cell editor over this one (down to
//! `LAYOUT_DEPTH_MAX`).
//!
//! **Done** reads the editor back into blocks and hands them to the card, which
//! keeps the whole edited layout as one undo step in the editor it is in; a
//! refusal (content nested too deep, say) shows here and the dialog stays.
//! **Cancel** (or Escape) drops what was written, asking first if anything was.
//! The cell editors' figures share the main editor's store (`figure_store`).
//!
//! The dialogs stack: the innermost has the keyboard and the clipboard
//! (`figure_clipboard` asks `figure_store::innermost`). Opening another entry
//! closes them all, unkept.

use std::rc::Rc;

use ferropress_core::block::{Block, BlockTree};
use ferropress_editor_bridge as bridge;
use ferropress_editor_bridge::layout_edit::cell_content;
use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use rinch::reactive::{Effect, untracked};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::DocNode;
use rinch_web::{Editor, EditorHandle, TabBehavior, create_editor};
use wasm_bindgen_futures::spawn_local;

use super::editor_screen::{BlockHover, block_handles};
use super::figure_card::style_menu::BlockStyles;
use super::figure_card::{self, Nesting};
use super::figure_store::{self, Nested};
use super::media_picker::Picker;
use super::modal::close_on_escape;
use super::toolbar::color::Colors;
use super::toolbar::font_size::FontSizes;
use super::toolbar::{change_tick, editor_toolbar};
use super::{AuthCtx, dom};

/// What a layout card asks the cell editor to open.
pub(super) struct CellRequest {
    /// The cell's place, for the dialog's heading ("Cell 2 of 3").
    pub label: String,
    /// How deep the cell's layout sits (1 for a layout in the document itself).
    pub depth: usize,
    /// The cell's blocks now.
    pub blocks: Vec<Block>,
    /// Keep the written blocks in the cell (one undo step in the card's editor);
    /// `Err` says why they can't be kept, and the dialog stays open.
    pub done: Rc<dyn Fn(Vec<Block>) -> Result<(), String>>,
}

/// One open cell editor.
#[derive(Clone)]
struct Session {
    id: u64,
    /// The headings of the cells it sits in, outermost first, this one last.
    crumbs: Vec<String>,
    depth: usize,
    blocks: Vec<Block>,
    done: Rc<dyn Fn(Vec<Block>) -> Result<(), String>>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// The cell editors of the editor view: open one with [`CellEditor::open`];
/// [`cell_editor_host`] draws them.
#[derive(Clone, Copy)]
pub(super) struct CellEditor {
    sessions: Signal<Vec<Session>>,
    next_id: Signal<u64>,
    pub(super) picker: Picker,
    pub(super) auth: AuthCtx,
    /// The active theme's block styles, for the cards' Style menus in every editor
    /// of the view (the post's own and each cell's).
    pub(super) styles: BlockStyles,
    /// The active theme's font sizes, for the toolbar of each of those editors.
    pub(super) sizes: FontSizes,
    /// The active theme's text colours, for the same toolbars.
    pub(super) colors: Colors,
}

impl CellEditor {
    /// No cell editor open yet. Created by the editor view, so they close with it.
    pub(super) fn new(
        picker: Picker,
        auth: AuthCtx,
        styles: BlockStyles,
        sizes: FontSizes,
        colors: Colors,
    ) -> Self {
        CellEditor {
            sessions: Signal::new(Vec::new()),
            next_id: Signal::new(1),
            picker,
            auth,
            styles,
            sizes,
            colors,
        }
    }

    /// Open a cell editor over the others.
    pub(super) fn open(self, request: CellRequest) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let mut crumbs: Vec<String> = self.sessions.with(|s| {
            s.last()
                .map(|outer| outer.crumbs.clone())
                .unwrap_or_default()
        });
        crumbs.push(request.label);
        self.sessions.update(|s| {
            s.push(Session {
                id,
                crumbs,
                depth: request.depth,
                blocks: request.blocks,
                done: request.done,
            })
        });
    }

    /// Close the cell editor `id`, and any opened over it.
    fn close(self, id: u64) {
        self.sessions.update(|s| {
            if let Some(at) = s.iter().position(|e| e.id == id) {
                s.truncate(at);
            }
        });
    }
}

/// The open cell editors, each a dialog over the last. `editor_session` is the
/// editor view's: when another entry is opened, they all close, unkept.
#[component]
pub(super) fn cell_editor_host(cells: CellEditor, editor_session: Signal<u64>) -> NodeHandle {
    Effect::new(move || {
        editor_session.get();
        untracked(|| {
            if cells.sessions.with(|s| !s.is_empty()) {
                cells.sessions.set(Vec::new());
            }
        });
    });
    rsx! {
        div { class: "celled-host",
            for session in cells.sessions.get() {
                div { key: session.id, {cell_dialog(__scope, cells, session.clone())} }
            }
        }
    }
}

/// The element id of the dialog at `depth`: each depth holds one at most.
fn dialog_id(depth: usize) -> String {
    format!("fp-celled-{depth}")
}

/// Load `blocks` into a fresh editor (figures held in the shared store). `Err`
/// when they can't be shown: Done then refuses, rather than empty the cell.
fn load(blocks: &[Block]) -> (EditorHandle, Result<DocNode, String>) {
    let handle = create_editor();
    // Before anything is loaded: adding a plugin resets the undo history.
    handle.add_plugin(Rc::new(bridge::MarkdownShortcuts));
    let schema = Schema::starter_kit();
    let tree = BlockTree::from_blocks(blocks.to_vec());
    let node = figure_store::with(|figures| {
        let doc = bridge::block_tree_to_editor_doc(&tree, figures);
        schema.node_from_doc(&doc).map_err(|e| e.to_string())
    });
    let loaded = node.and_then(|node| {
        handle.load_doc(node);
        handle.doc().to_doc().map_err(|e| e.to_string())
    });
    (handle, loaded)
}

/// The blocks `handle` holds, as a cell's content.
fn read_back(handle: &EditorHandle) -> Result<Vec<Block>, String> {
    let doc = handle.doc().to_doc().map_err(|e| e.to_string())?;
    let tree = figure_store::with(|figures| bridge::editor_doc_to_block_tree(&doc, figures))
        .map_err(|e| e.to_string())?;
    Ok(cell_content(tree.blocks))
}

/// One cell editor's dialog.
#[component]
fn cell_dialog(cells: CellEditor, session: Session) -> NodeHandle {
    let notice = Signal::new(String::new());
    let (handle, loaded) = load(&session.blocks);
    let initial = match loaded {
        Ok(doc) => Some(doc),
        Err(e) => {
            notice.set(format!(
                "This cell holds content the editor couldn\u{2019}t load ({e}); Done is off so it isn\u{2019}t lost."
            ));
            None
        }
    };
    let can_keep = initial.is_some();
    let editor = Signal::new(handle);
    let id = session.id;
    figure_store::open_nested(Nested {
        id,
        editor: editor.get(),
        notice,
    });
    __scope.on_cleanup(move || figure_store::close_nested(id));
    figure_card::register(
        editor,
        cells.picker,
        Nesting {
            cells,
            depth: session.depth,
        },
    );
    let tick = change_tick(editor);
    // Its document, for the block handle (which follows it), never changes.
    let doc_session = Signal::new(id);
    let root_selector = format!("#{} .sheet", dialog_id(session.depth));
    let hover = BlockHover::new_in(root_selector, session.depth);

    let dirty = move || {
        let now = editor.get().doc().to_doc().ok();
        now != initial
    };
    let cancel = move || {
        if dirty() && !dom::confirm("Drop what you wrote in this cell?") {
            return;
        }
        cells.close(id);
    };
    let done = {
        let keep = session.done.clone();
        move || {
            if !can_keep {
                return;
            }
            match read_back(&editor.get()).and_then(|blocks| keep(blocks)) {
                Ok(()) => cells.close(id),
                Err(why) => notice.set(why),
            }
        }
    };
    let crumbs = session.crumbs.join(" \u{203a} ");
    let title_id = format!("fp-celled-title-{}", session.depth);
    let labelled_by = title_id.clone();
    let on_cancel = cancel.clone();

    let root = rsx! {
        div { class: "celled", id: dialog_id(session.depth),
            div { class: "celled__plate", role: "dialog", aria-modal: "true", aria-labelledby: labelled_by,
                div { class: "celled__head",
                    div { class: "celled__titles",
                        span { class: "celled__crumb", {format!("Layout \u{203a} {crumbs}")} }
                        h2 { class: "celled__title", id: title_id, "Edit cell" }
                    }
                    span { class: "celled__spacer" }
                    button { class: "btn btn--quiet", r#type: "button", style: "width:auto", onclick: on_cancel, "Cancel" }
                    button { class: "btn btn--primary", r#type: "button", style: "width:auto",
                        disabled: !can_keep, onclick: done, "Done" }
                }
                {editor_toolbar(__scope, editor, tick, doc_session, notice, cells)}
                div { class: "sheet",
                    onmousemove: move || hover.track(),
                    onmouseleave: move || hover.leave(),
                    div { class: "sheet__col",
                        Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables,
                            {block_handles(__scope, editor, tick, doc_session, notice, cells.picker, hover)}
                        }
                    }
                }
                if !notice.get().is_empty() {
                    p { class: "celled__notice", role: "alert", {move || notice.get()} }
                }
            }
        }
    };
    close_on_escape(__scope, &root, || true, cancel);
    // The keyboard goes to the cell's text once the dialog is on the page.
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if editor.is_alive() {
            editor.get().focus();
        }
    });
    root
}
