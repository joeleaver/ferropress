//! The admin's one [`Figures`] store: the image and gallery blocks the editor's
//! figure atoms point at (see `ferropress_editor_bridge::figures`). Loading a
//! document holds its figures here, the figure cards hold each edit here under a
//! new key, and a save reads them back. Entries are never changed or dropped, so
//! undo and redo across any document opened in this tab always find their figure.
//! It lives as long as the page, like the editor it serves.

use std::cell::RefCell;

use ferropress_core::block::Block;
use ferropress_editor_bridge::Figures;

thread_local! {
    static FIGURES: RefCell<Figures> = RefCell::new(Figures::new());
}

/// Run `f` with the store, to read or hold figures.
pub(super) fn with<R>(f: impl FnOnce(&mut Figures) -> R) -> R {
    FIGURES.with(|figures| f(&mut figures.borrow_mut()))
}

/// Hold `block` under a fresh key; `None` when it isn't a figure.
pub(super) fn hold(block: Block) -> Option<String> {
    with(|figures| figures.hold(block))
}

/// A copy of the figure held under `key`.
pub(super) fn get(key: &str) -> Option<Block> {
    with(|figures| figures.get(key).cloned())
}
