//! The admin's one [`Figures`] store: the image and gallery blocks the editor's
//! figure atoms point at (see `ferropress_editor_bridge::figures`). Loading a
//! document holds its figures here, the figure cards hold each edit here under a
//! new key, a paste from another tab adopts its figures here, and a save reads
//! them back.
//!
//! Entries are never changed, so undo and redo always find their figure. They are
//! dropped once neither the document nor its undo history can point at them
//! (`Figures::collect`): when a document is loaded ([`collect_now`]: a load starts
//! a new history), and, on the next tick after a hold, whenever the store has
//! doubled since the last collection. So the store stays the size of what the
//! editor can still show, however long the page is open.

use std::cell::{Cell, RefCell};

use ferropress_core::block::Block;
use ferropress_editor_bridge::Figures;
use gloo_timers::future::TimeoutFuture;
use rinch_web::EditorHandle;
use wasm_bindgen_futures::spawn_local;

thread_local! {
    static FIGURES: RefCell<Figures> = RefCell::new(Figures::new());
    /// The editor whose document and history decide what is kept.
    static EDITOR: RefCell<Option<EditorHandle>> = const { RefCell::new(None) };
    /// A collection is already scheduled for the next tick.
    static SCHEDULED: Cell<bool> = const { Cell::new(false) };
}

/// Serve `editor`: the admin's one rich-text editor, for as long as the page.
pub(super) fn attach(editor: EditorHandle) {
    EDITOR.with(|e| *e.borrow_mut() = Some(editor));
}

/// Run `f` with the store, to read or hold figures.
pub(super) fn with<R>(f: impl FnOnce(&mut Figures) -> R) -> R {
    FIGURES.with(|figures| f(&mut figures.borrow_mut()))
}

/// Hold `block` under a fresh key; `None` when it isn't a figure.
pub(super) fn hold(block: Block) -> Option<String> {
    let key = with(|figures| figures.hold(block));
    collect_soon_if_grown();
    key
}

/// Hold `block` under the `key` another tab gave it (a pasted figure); `false`
/// when it isn't a figure.
pub(super) fn adopt(key: String, block: Block) -> bool {
    let adopted = with(|figures| figures.adopt(key, block));
    collect_soon_if_grown();
    adopted
}

/// A copy of the figure held under `key`.
pub(super) fn get(key: &str) -> Option<Block> {
    with(|figures| figures.get(key).cloned())
}

/// Drop what the editor's document and history no longer reach, now. Called
/// right after a document is loaded.
pub(super) fn collect_now() {
    let Some(state) = EDITOR.with(|e| e.borrow().as_ref().map(EditorHandle::state)) else {
        return;
    };
    with(|figures| figures.collect(&state));
}

/// Collect on the next tick when the store has grown enough. Not at once: a key
/// is held just before the atom is pointed at it, and the collection walks the
/// editor's state, which must not be read while an edit is being made.
fn collect_soon_if_grown() {
    if !with(|figures| figures.wants_collect()) || SCHEDULED.with(Cell::get) {
        return;
    }
    SCHEDULED.with(|s| s.set(true));
    spawn_local(async {
        TimeoutFuture::new(0).await;
        SCHEDULED.with(|s| s.set(false));
        collect_now();
    });
}
