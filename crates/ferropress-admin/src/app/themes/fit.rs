//! The section fills the window below the admin's header, and the editor fills
//! it below the section's own masthead, so the problems list under the code
//! stays on screen. The header's height isn't fixed (its nav wraps onto a
//! second row in a narrow window), so where each starts is measured, once it
//! is on screen and again whenever the window resizes, rather than guessed in
//! the stylesheet.

use rinch::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// The section's root.
pub(super) const SECTION: &str = ".te";
/// The editor's grid.
pub(super) const EDITOR: &str = ".te .ed";

/// The top of the element `selector` finds, in page pixels: a signal kept
/// current for the rest of the page (the resize listener lives as long as the
/// page, one per screen bundle). Zero until measured.
pub(super) fn follow_top(selector: &'static str) -> Signal<f64> {
    let top = Signal::new(0.0);
    if let Some(window) = web_sys::window() {
        let on_resize = Closure::<dyn FnMut()>::new(move || measure(selector, top));
        // Without the listener the editor keeps the size it was measured at;
        // the code and the problems list still scroll.
        let _ =
            window.add_event_listener_with_callback("resize", on_resize.as_ref().unchecked_ref());
        on_resize.forget();
    }
    top
}

/// Measure where `selector`'s element starts, after the next layout (it may
/// have only just been built). Nothing on screen: nothing to measure.
pub(super) fn measure_soon(selector: &'static str, top: Signal<f64>) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let frame = Closure::once_into_js(move || measure(selector, top));
    // A browser with no animation frames measures on the next resize instead.
    let _ = window.request_animation_frame(frame.unchecked_ref());
}

fn measure(selector: &'static str, top: Signal<f64>) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let element = window
        .document()
        .and_then(|d| d.query_selector(selector).ok().flatten());
    if let Some(element) = element {
        let scrolled = window.scroll_y().unwrap_or(0.0);
        top.set(page_top(element.get_bounding_client_rect().top(), scrolled));
    }
}

/// The page offset of an element at `viewport_top` with the page scrolled by
/// `scrolled`, in whole pixels.
fn page_top(viewport_top: f64, scrolled: f64) -> f64 {
    (viewport_top + scrolled).max(0.0).round()
}

/// A rule sizing `property` to the window below a measured top (none before
/// it is measured; the stylesheet's minimum holds then).
pub(super) fn fill_below(property: &str, top: f64) -> String {
    if top > 0.0 {
        format!("{property}:calc(100dvh - {top}px)")
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_counts_the_scroll_and_never_goes_negative() {
        assert_eq!(page_top(95.4, 0.0), 95.0);
        assert_eq!(page_top(-40.0, 135.0), 95.0);
        assert_eq!(page_top(-10.0, 0.0), 0.0);
    }

    #[test]
    fn no_height_until_measured() {
        assert_eq!(fill_below("height", 0.0), "");
        assert_eq!(fill_below("height", 141.0), "height:calc(100dvh - 141px)");
        assert_eq!(
            fill_below("min-height", 95.0),
            "min-height:calc(100dvh - 95px)"
        );
    }
}
