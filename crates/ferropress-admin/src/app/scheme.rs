//! The admin's colour scheme: light, dark, or the system's. The choice is kept
//! per browser (localStorage) and applied as `data-theme` on the root element,
//! which the stylesheet's tokens key on (`styles/foundation.rs`); with no
//! choice stored, the tokens follow `prefers-color-scheme`.
//!
//! The pure part (what a stored value means, what the toggle does) is tested
//! here; [`SchemeCtx`] holds the signals and does the browser I/O.

use rinch::prelude::*;
use rinch::reactive::Effect;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// The localStorage key holding the choice.
const STORAGE_KEY: &str = "fp-admin-scheme";
const DARK_QUERY: &str = "(prefers-color-scheme: dark)";

/// The viewer's choice.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Scheme {
    /// Follow the system's light or dark setting.
    #[default]
    System,
    Light,
    Dark,
}

impl Scheme {
    /// The choice a stored value names. Anything unknown (or nothing stored)
    /// follows the system.
    fn parse(stored: Option<&str>) -> Scheme {
        match stored {
            Some("light") => Scheme::Light,
            Some("dark") => Scheme::Dark,
            _ => Scheme::System,
        }
    }

    /// The stored value and `data-theme` attribute (`None`: neither is set).
    fn as_attr(self) -> Option<&'static str> {
        match self {
            Scheme::System => None,
            Scheme::Light => Some("light"),
            Scheme::Dark => Some("dark"),
        }
    }

    /// Whether the admin shows dark, given the system's setting.
    pub(super) fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Scheme::System => system_dark,
            Scheme::Light => false,
            Scheme::Dark => true,
        }
    }

    /// The choice after the toggle: the opposite of what shows now. When that
    /// is what the system shows anyway, the choice goes back to following the
    /// system, so a viewer who toggles twice is where they started.
    fn toggled(self, system_dark: bool) -> Scheme {
        let want_dark = !self.is_dark(system_dark);
        if want_dark == system_dark {
            Scheme::System
        } else if want_dark {
            Scheme::Dark
        } else {
            Scheme::Light
        }
    }
}

/// The scheme's signals. `Copy`, like the other context bundles.
#[derive(Clone, Copy)]
pub(super) struct SchemeCtx {
    choice: Signal<Scheme>,
    system_dark: Signal<bool>,
    /// Whether the admin shows dark now (the code editor's colours follow it).
    pub(super) dark: Memo<bool>,
}

impl SchemeCtx {
    /// Read the stored choice and the system's setting, apply the choice, and
    /// keep following the system's setting for as long as the page lives.
    pub(super) fn install() -> Self {
        let window = web_sys::window();
        let stored = window
            .as_ref()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(STORAGE_KEY).ok().flatten());
        let choice = Signal::new(Scheme::parse(stored.as_deref()));
        let query = window
            .as_ref()
            .and_then(|w| w.match_media(DARK_QUERY).ok().flatten());
        let system_dark = Signal::new(query.as_ref().is_some_and(|q| q.matches()));
        if let Some(query) = query {
            let on_change = Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(
                move |event: web_sys::MediaQueryListEvent| system_dark.set(event.matches()),
            );
            // A listener that cannot be added leaves the code editor on the
            // scheme it started with; the stylesheet still follows the system.
            let _ = query
                .add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
            on_change.forget();
        }
        apply(choice.get());
        let dark = Memo::new(move || choice.get().is_dark(system_dark.get()));
        SchemeCtx {
            choice,
            system_dark,
            dark,
        }
    }

    /// Switch between light and dark, and remember it in this browser.
    pub(super) fn toggle(self) {
        let next = self.choice.get().toggled(self.system_dark.get());
        self.choice.set(next);
        apply(next);
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            // Storage refused (private mode, quota): the choice still holds for
            // this page, it just isn't remembered.
            let _ = match next.as_attr() {
                Some(value) => storage.set_item(STORAGE_KEY, value),
                None => storage.remove_item(STORAGE_KEY),
            };
        }
    }

    /// Keep `on_dark` called with the scheme showing, now and on every change.
    pub(super) fn follow(self, on_dark: impl Fn(bool) + 'static) {
        let dark = self.dark;
        Effect::new(move || on_dark(dark.get()));
    }
}

/// Set (or clear) `data-theme` on the root element.
fn apply(choice: Scheme) {
    let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    else {
        return;
    };
    let _ = match choice.as_attr() {
        Some(value) => root.set_attribute("data-theme", value),
        None => root.remove_attribute("data-theme"),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_value_names_its_scheme_and_anything_else_follows_the_system() {
        assert_eq!(Scheme::parse(Some("light")), Scheme::Light);
        assert_eq!(Scheme::parse(Some("dark")), Scheme::Dark);
        assert_eq!(Scheme::parse(Some("sepia")), Scheme::System);
        assert_eq!(Scheme::parse(None), Scheme::System);
        for scheme in [Scheme::System, Scheme::Light, Scheme::Dark] {
            assert_eq!(Scheme::parse(scheme.as_attr()), scheme, "round trip");
        }
    }

    #[test]
    fn the_system_choice_shows_what_the_system_shows() {
        assert!(Scheme::System.is_dark(true));
        assert!(!Scheme::System.is_dark(false));
        assert!(Scheme::Dark.is_dark(false));
        assert!(!Scheme::Light.is_dark(true));
    }

    #[test]
    fn the_toggle_always_flips_what_shows() {
        for system_dark in [false, true] {
            for scheme in [Scheme::System, Scheme::Light, Scheme::Dark] {
                assert_ne!(
                    scheme.toggled(system_dark).is_dark(system_dark),
                    scheme.is_dark(system_dark),
                    "{scheme:?}, system dark {system_dark}"
                );
            }
        }
    }

    #[test]
    fn toggling_twice_goes_back_to_following_the_system() {
        for system_dark in [false, true] {
            let once = Scheme::System.toggled(system_dark);
            assert_ne!(once, Scheme::System);
            assert_eq!(once.toggled(system_dark), Scheme::System);
        }
    }
}
