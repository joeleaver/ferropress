//! The admin's own overlays on rinch's overlay machinery: Escape through the
//! dismiss stack, and the keyboard kept inside a modal dialog (issue #13).
//!
//! The pickers and the sidebar drawer are plain markup styled by the admin's
//! stylesheet rather than rinch's `Modal` and `Drawer` components, so they join
//! the machinery those components use instead of re-implementing it:
//!
//! - **Escape** is an entry on rinch's dismiss stack
//!   ([`push_dismiss_handler_within`]), offered every Escape press whatever
//!   has the focus. An `onkeydown` on the overlay hears Escape only while the
//!   focus is inside it, and the focus falls out the moment the focused element
//!   is removed: a candidate row dropped by a new search, or a tab switch,
//!   leaves the focus on `<body>`, where the overlay's handler never hears the
//!   key. The entry is anchored at the overlay's root, so an overlay rinch
//!   renders *inside* it (a popover) is still asked first.
//! - **Tab** stays inside a modal dialog: rinch's `data-trap-focus`, through
//!   the same `arm_trap_focus` rinch's `Modal` uses.
//! - **The focus itself** comes back to the dialog when it falls out: after
//!   each reactive update, if the focused element is no longer inside an open
//!   modal (the element holding it was just removed), the dialog's root takes
//!   it. Rinch's `Modal` moves the focus in when it opens and back when it
//!   closes, but nothing returns it when the focused element is replaced while
//!   the dialog stays open.
//! - **The opener gets the focus back** when the overlay closes ([`Opener`]),
//!   as a browser's `<dialog>` hands it back on `close()`. Rinch's own
//!   `restore_focus` does this for its `Modal`, but it is a no-op on
//!   rinch-core's headless test document, so the close paths here move the
//!   focus with [`NodeHandle::focus`], which that document models, and are
//!   tested there.

use std::cell::RefCell;
use std::rc::Rc;

use rinch::components::overlay_focus::arm_trap_focus;
use rinch::prelude::*;

/// Close an overlay on Escape for as long as `root` stays mounted, wherever
/// the focus is: while `is_open()` and `root` is on screen, the key runs
/// `close` and goes no further; otherwise it is left to whatever else wants
/// it.
///
/// An overlay that stays mounted while closed (the drawer) passes its open
/// state, read reactively; one mounted only while open (the pickers, the
/// dialogs) passes `|| true`. The entry goes on rinch's dismiss stack each
/// time the overlay **opens** and comes off when it closes, so of two
/// overlays the DOM does not nest, the one opened last is asked first: the
/// drawer opened over the media details' sheet closes before the sheet does,
/// although the drawer was mounted long before. `is_open` is asked again on
/// every press. "On screen" is rinch's own rule (#802): a picker whose view an
/// ancestor has hidden must not swallow an Escape the user cannot see it
/// answer. (The headless test document reports every node as rendered, so that
/// branch is proven in the browser, not by `modal_tests`.)
pub(super) fn close_on_escape(
    scope: &mut RenderScope,
    root: &NodeHandle,
    is_open: impl Fn() -> bool + 'static,
    close: impl Fn() + 'static,
) {
    let is_open = Rc::new(is_open);
    let close = Rc::new(close);
    let entry: Rc<RefCell<Option<DismissHandle>>> = Rc::default();
    let slot = entry.clone();
    let anchor = root.clone();
    scope.create_effect(move || {
        let open = is_open();
        // Taken out before the push or the drop, so neither runs under the
        // borrow (a drop can run from inside a dispatch).
        let held = slot.borrow_mut().take();
        let held = match (open, held) {
            (true, None) => {
                let (asks, closes, shown) = (is_open.clone(), close.clone(), anchor.clone());
                Some(untracked(|| {
                    push_dismiss_handler_within(&anchor, move || {
                        if !asks() || !shown.is_rendered() {
                            return false;
                        }
                        closes();
                        true
                    })
                }))
            }
            // Still open (the state was written without a change): keep the
            // entry where it is on the stack.
            (true, held @ Some(_)) => held,
            (false, _) => None,
        };
        *slot.borrow_mut() = held;
    });
    // Unmounting releases the entry; without this it would outlive the
    // overlay until rinch's liveness check dropped it.
    scope.on_cleanup(move || drop(entry.borrow_mut().take()));
}

/// Keep the keyboard inside a modal dialog mounted (only while open) at
/// `root`: Tab cycles within it, and if the focused element is removed while
/// the dialog is open, the focus returns to `root` rather than staying on the
/// page behind. `root` must be focusable (`tabindex: "-1"`). When the dialog
/// is unmounted (closed), the focus goes back to whatever held it when the
/// dialog was mounted (its [`Opener`]), if that is still on the page.
///
/// The check runs after each reactive update has reached the DOM
/// ([`rinch_core::subscribe_signal_change`]), so it sees the tree with the
/// focused row already gone, and it moves the focus only when it is outside
/// the dialog: typing, clicking and tabbing inside it are left alone.
///
/// "Inside" is read through rinch ([`NodeHandle::active_element`]), which names
/// only elements rinch created: a dialog must hold nothing else focusable (no
/// hand-made DOM), or the focus would be pulled off it at the next update. A
/// modal also owns the keyboard while open, so a control outside it that takes
/// the focus (none exists today) would lose it again at the next update.
pub(super) fn keep_focus_inside(scope: &mut RenderScope, root: &NodeHandle) {
    // Read before anything below can move the focus into the dialog.
    let opener = Opener::default();
    opener.remember(root);
    arm_trap_focus(scope, root, true, true, None);
    let dialog = root.clone();
    let watch = rinch_core::subscribe_signal_change(move || {
        // Closing unmounts the dialog in the same update; a detached root has
        // nothing left to hold the focus.
        if dialog.is_connected() && !focus_within(&dialog) {
            dialog.focus();
        }
    });
    scope.on_cleanup(move || {
        // The watch goes first: while the closing dialog is still attached it
        // would pull the focus straight back off the opener.
        drop(watch);
        opener.restore();
    });
}

/// Whatever held the keyboard when an overlay opened, to give it back when the
/// overlay closes (a browser's `<dialog>` returns the focus the same way).
///
/// Rinch's web backend focuses a pressed button itself, so after a click the
/// opener is the button that was clicked, in every browser. `None` (nothing
/// rinch made held the focus) gives nothing back.
#[derive(Clone, Default)]
pub(super) struct Opener(Rc<RefCell<Option<NodeHandle>>>);

impl Opener {
    /// Remember the element focused now in `node`'s document.
    pub(super) fn remember(&self, node: &NodeHandle) {
        *self.0.borrow_mut() = node.active_element();
    }

    /// Focus the remembered element, once, if it is still on the page and
    /// shown. One that went with the overlay's own update (a row the dialog
    /// deleted), or that is hidden now (inside a closed panel), is left alone
    /// rather than given a focus nobody can see.
    pub(super) fn restore(&self) {
        let opener = self.0.borrow_mut().take();
        if let Some(opener) = opener
            && opener.is_connected()
            && opener.is_rendered()
        {
            opener.focus();
        }
    }
}

/// Whether the focused element of `root`'s document is `root` or inside it.
/// An unknown focus (`None`: nothing rinch made holds it) is not inside.
fn focus_within(root: &NodeHandle) -> bool {
    let mut node = root.active_element();
    while let Some(n) = node {
        if n.node_id() == root.node_id() {
            return true;
        }
        node = n.parent_node();
    }
    false
}

/// The first element at or under `node` whose class list holds `class`, for
/// the tests that mount screens on rinch-core's headless document, which
/// answers no CSS selectors.
#[cfg(test)]
pub(super) fn find_class(node: &NodeHandle, class: &str) -> Option<NodeHandle> {
    let has = node
        .get_attribute("class")
        .is_some_and(|c| c.split_whitespace().any(|c| c == class));
    if has {
        return Some(node.clone());
    }
    node.children().iter().find_map(|c| find_class(c, class))
}

#[cfg(test)]
#[path = "modal_tests.rs"]
mod tests;
