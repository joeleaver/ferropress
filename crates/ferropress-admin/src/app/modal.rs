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

use rinch::components::overlay_focus::arm_trap_focus;
use rinch::prelude::*;

/// Close an overlay on Escape for as long as `root` stays mounted, wherever
/// the focus is: while `is_open()` and `root` is on screen, the key runs
/// `close` and goes no further; otherwise it is left to whatever else wants
/// it.
///
/// `is_open` is asked on every press, so an overlay that stays mounted while
/// closed (the drawer) passes its open state; one mounted only while open (the
/// pickers) passes `|| true`. "On screen" is rinch's own rule (#802): a
/// picker whose view an ancestor has hidden must not swallow an Escape the user
/// cannot see it answer. (The headless test document reports every node as
/// rendered, so that branch is proven in the browser, not by `modal_tests`.)
pub(super) fn close_on_escape(
    scope: &mut RenderScope,
    root: &NodeHandle,
    is_open: impl Fn() -> bool + 'static,
    close: impl Fn() + 'static,
) {
    let shown = root.clone();
    let handle = push_dismiss_handler_within(root, move || {
        if !is_open() || !shown.is_rendered() {
            return false;
        }
        close();
        true
    });
    // Unmounting releases the entry; without this it would outlive the
    // overlay until rinch's liveness check dropped it.
    scope.on_cleanup(move || drop(handle));
}

/// Keep the keyboard inside a modal dialog mounted (only while open) at
/// `root`: Tab cycles within it, and if the focused element is removed while
/// the dialog is open, the focus returns to `root` rather than staying on the
/// page behind. `root` must be focusable (`tabindex: "-1"`).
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
    arm_trap_focus(scope, root, true, true, None);
    let dialog = root.clone();
    let watch = rinch_core::subscribe_signal_change(move || {
        // Closing unmounts the dialog in the same update; a detached root has
        // nothing left to hold the focus.
        if dialog.is_connected() && !focus_within(&dialog) {
            dialog.focus();
        }
    });
    scope.on_cleanup(move || drop(watch));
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

#[cfg(test)]
#[path = "modal_tests.rs"]
mod tests;
