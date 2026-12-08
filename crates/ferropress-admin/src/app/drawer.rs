//! The sidebar as a drawer on narrow windows (below 900px).
//!
//! The menu button in the top strip toggles it. Opening moves focus into the
//! drawer; Escape, a tap on the scrim, or picking a screen closes it, and a
//! close by Escape hands focus back to the menu button. Widening the window
//! past the breakpoint closes it too, so it never comes back already open.
//! While closed, the stylesheet hides it (`visibility: hidden`), so its links
//! take no keyboard focus.

use rinch::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use super::dom::focus_field;

/// The id of the sidebar `aside`, which the menu button controls.
pub(super) const SIDE_ID: &str = "fp-side";
/// The id of the menu button that opens and closes the drawer.
pub(super) const MENU_ID: &str = "fp-menu";
/// Where the drawer stops: the stylesheet's `@media (max-width: 899px)`.
const NARROW_QUERY: &str = "(max-width: 899px)";

/// Whether the sidebar drawer is open.
#[derive(Clone, Copy)]
pub(super) struct Drawer {
    open: Signal<bool>,
}

impl Drawer {
    /// A closed drawer that closes itself whenever the window crosses the
    /// breakpoint.
    pub(super) fn install() -> Self {
        let drawer = Drawer {
            open: Signal::new(false),
        };
        let query = web_sys::window().and_then(|w| w.match_media(NARROW_QUERY).ok().flatten());
        if let Some(query) = query {
            let on_change = Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(
                move |_: web_sys::MediaQueryListEvent| drawer.open.set(false),
            );
            // Without the listener a drawer left open on a wide window would
            // reappear open after narrowing; it still closes by every other means.
            let _ = query
                .add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
            on_change.forget();
        }
        drawer
    }

    /// Whether it is open (a reactive read).
    pub(super) fn is_open(self) -> bool {
        self.open.get()
    }

    /// Open it if closed (moving focus into it), close it if open.
    pub(super) fn toggle(self) {
        if self.open.get() {
            self.open.set(false);
        } else {
            self.open.set(true);
            focus_field(SIDE_ID);
        }
    }

    /// Close it, leaving focus where it is (picking a screen moves on anyway).
    pub(super) fn close(self) {
        self.open.set(false);
    }

    /// Escape inside the drawer: close it and give focus back to the menu
    /// button. Returns whether the key was handled (only while open, so Escape
    /// in the wide sidebar does nothing).
    pub(super) fn escape(self, key: &str) -> bool {
        if key != "Escape" || !self.open.get() {
            return false;
        }
        self.open.set(false);
        focus_field(MENU_ID);
        true
    }
}
