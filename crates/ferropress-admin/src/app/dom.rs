//! Browser helpers shared by every screen: the native confirm dialog, the
//! next-tick focus moves, copying to the clipboard, and the `beforeunload` guard
//! for unsaved editors.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::View;

/// A native `window.confirm`. Defaults to `true` when unavailable (a browser always has it).
pub(super) fn confirm(message: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.confirm_with_message(message).ok())
        .unwrap_or(true)
}

/// Put `text` on the clipboard. `false` when the browser refused (no permission, an
/// insecure context, or no clipboard at all), so the caller can say so.
pub(super) async fn copy_text(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let promise = window.navigator().clipboard().write_text(text);
    wasm_bindgen_futures::JsFuture::from(promise).await.is_ok()
}

/// Focus the first input in a just-opened `.media-modal` (the media and menu-item pickers),
/// on the next tick.
pub(super) fn focus_first_modal_input() {
    use wasm_bindgen::JsCast;
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Ok(Some(el)) = doc.query_selector(".media-modal input")
            && let Ok(html) = el.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = html.focus();
        }
    });
}

/// Focus a prefilled text field by id and select its text, on the next tick (as
/// [`focus_field`]), so typing replaces the suggestion rather than appending to it —
/// the way the browser's own `prompt()` dialog presented a default value.
pub(super) fn select_field(id: &str) {
    use wasm_bindgen::JsCast;
    let id = id.to_owned();
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Some(el) = doc.get_element_by_id(&id)
            && let Ok(input) = el.dyn_into::<web_sys::HtmlInputElement>()
        {
            let _ = input.focus();
            input.select();
        }
    });
}

/// Focus one element by id, on the next tick (so a just-mounted/reactively-swapped
/// element exists in the DOM first) — the Terms SF16 focus-management idiom: the
/// term form's Name field after a save, or a form field a server error names
/// (`#term-editor-slug`).
pub(super) fn focus_field(id: &str) {
    use wasm_bindgen::JsCast;
    let id = id.to_owned();
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Some(el) = doc.get_element_by_id(&id)
            && let Ok(html) = el.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = html.focus();
        }
    });
}

/// Focus the text area `id` and put the caret at `offset` (in UTF-16 units, as its
/// selection counts them), on the next tick (as [`focus_field`]).
pub(super) fn caret_at(id: &str, offset: usize) {
    use wasm_bindgen::JsCast;
    let id = id.to_owned();
    let at = u32::try_from(offset).unwrap_or(u32::MAX);
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Some(el) = doc.get_element_by_id(&id)
            && let Ok(area) = el.dyn_into::<web_sys::HtmlTextAreaElement>()
        {
            let _ = area.focus();
            let _ = area.set_selection_range(at, at);
        }
    });
}

/// Whether an editor has unsaved changes, asked when the tab is about to close.
pub(super) type UnsavedCheck = Box<dyn Fn() -> bool>;

/// Install a `beforeunload` guard so a tab close/reload while a menu edit is unsaved
/// prompts the browser's leave-confirmation. Gated on being IN the menu editor (F8): a
/// menu action that 401s routes to Login but leaves `dirty` set, and without the view
/// gate the guard would then fire a spurious prompt on the unrelated Posts list.
/// `guards`: one `(dirty, expected_view)` pair per unsaved-changes editor — SF16
/// widens this from the menu editor alone to also cover the term form, sharing
/// the ONE app-wide `view` signal (there is only ever one `Signal<View>`) rather
/// than installing a second, independent `beforeunload` listener. Each guard asks
/// its editor whether it has unsaved changes (a flag, or the post editor's
/// comparison with what the server has).
pub(super) fn install_beforeunload_guard(view: Signal<View>, guards: Vec<(UnsavedCheck, View)>) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let Some(window) = web_sys::window() else {
        return;
    };
    let cb = Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(
        move |e: web_sys::BeforeUnloadEvent| {
            let current = view.get();
            if guards
                .iter()
                .any(|(dirty, expected)| current == *expected && dirty())
            {
                e.prevent_default();
                e.set_return_value("");
            }
        },
    );
    let _ = window.add_event_listener_with_callback("beforeunload", cb.as_ref().unchecked_ref());
    cb.forget();
}
