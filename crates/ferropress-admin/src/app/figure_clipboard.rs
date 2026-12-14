//! Figures copied out of the editor and pasted into another tab's editor (see
//! `ferropress_editor_bridge::figure_clipboard`).
//!
//! rinch copies a figure as an atom naming its key in this tab's
//! [`figure_store`]; another tab's store doesn't hold that key. So:
//!
//! - **Copy / cut** put the copied figures' blocks on the clipboard as well, under
//!   [`FIGURES_MIME`], before rinch writes its html and text.
//! - **Paste** of html naming keys this store doesn't hold is taken out of rinch's
//!   hands: the blocks come from that clipboard entry, their media is checked to
//!   be in this site's library, then they are adopted under their keys and the
//!   paste is made where it was aimed, as rinch would have made it. A figure that
//!   can't be kept (no block came with it, the block is invalid, its picture
//!   isn't in this library) refuses the whole paste with a notice: nothing is
//!   pasted, so nothing is quietly lost.
//!
//! The listeners are the window's, in the capture phase (ahead of rinch's own on
//! its input field), for the life of the page. They act only on a clipboard
//! event aimed at rinch's input field while the post or page editor is showing;
//! a paste into a figure card's caption, or anywhere else, is left alone.
//!
//! While a layout cell's editor (`cell_editor`) is open, the clipboard is the
//! innermost one's: it is the one with the keyboard, over the others.

use std::collections::BTreeSet;

use ferropress_core::block::Block;
use ferropress_editor_bridge::figure_clipboard::{FIGURES_MIME, figure_keys_in_html, media_of};
use ferropress_editor_bridge::figures::figure_keys;
use rinch::prelude::Signal;
use rinch_editor_core::serialize::html::clipboard_slice;
use rinch_editor_core::{PasteContent, Selection};
use rinch_web::{EditorHandle, SelectionAnchor};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::spawn_local;

use super::editor_screen::EditorCtx;
use super::{View, api, figure_store};

/// The attribute rinch marks its hidden input field with: every clipboard event
/// meant for a rinch editor is aimed at it.
const RINCH_INPUT_ATTR: &str = "data-pm-capture";

/// Install the copy, cut and paste listeners for the page's lifetime.
pub(super) fn install(ectx: EditorCtx) {
    let Some(window) = web_sys::window() else {
        return;
    };
    for event in ["copy", "cut"] {
        let on_copy = Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(
            move |e: web_sys::ClipboardEvent| on_copy(&e, ectx),
        );
        // Without it a figure copied here still pastes in this tab; another tab
        // refuses it with a notice rather than losing it.
        let _ = window.add_event_listener_with_callback_and_bool(
            event,
            on_copy.as_ref().unchecked_ref(),
            true,
        );
        on_copy.forget();
    }
    let on_paste =
        Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(move |e: web_sys::ClipboardEvent| {
            on_paste(&e, ectx)
        });
    let _ = window.add_event_listener_with_callback_and_bool(
        "paste",
        on_paste.as_ref().unchecked_ref(),
        true,
    );
    on_paste.forget();
}

/// The editor a clipboard event is for: the innermost open cell editor, else the
/// post or page editor.
#[derive(Clone)]
struct Target {
    editor: EditorHandle,
    notice: Signal<String>,
    /// The cell editor's id, or none for the entry's own editor.
    cell: Option<u64>,
}

impl Target {
    fn now(ectx: EditorCtx) -> Target {
        match figure_store::innermost() {
            Some(nested) => Target {
                editor: nested.editor,
                notice: nested.notice,
                cell: Some(nested.id),
            },
            None => Target {
                editor: ectx.editor.get(),
                notice: ectx.notice,
                cell: None,
            },
        }
    }
}

/// The event is a clipboard event for the post or page editor.
fn for_the_editor(e: &web_sys::ClipboardEvent, ectx: EditorCtx) -> bool {
    ectx.auth.view.get() == View::Editor
        && e.target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| el.has_attribute(RINCH_INPUT_ATTR))
}

/// Copy or cut: put the selection's figures' blocks on the clipboard beside what
/// rinch writes.
fn on_copy(e: &web_sys::ClipboardEvent, ectx: EditorCtx) {
    if !for_the_editor(e, ectx) {
        return;
    }
    let state = Target::now(ectx).editor.state();
    let selection = &state.selection;
    if selection.is_empty() || matches!(selection, Selection::Cell(_)) {
        return;
    }
    let Ok(slice) = clipboard_slice(&state.doc, selection.from().0, selection.to().0) else {
        return;
    };
    let keys = figure_keys(&slice.content);
    if keys.is_empty() {
        return;
    }
    if let Some(payload) = figure_store::with(|figures| figures.clipboard_payload(&keys))
        && let Some(data) = e.clipboard_data()
    {
        let _ = data.set_data(FIGURES_MIME, &payload);
    }
}

/// Paste: let rinch paste unless the html names figures this tab doesn't hold;
/// then keep them (checked) or refuse the paste, visibly.
fn on_paste(e: &web_sys::ClipboardEvent, ectx: EditorCtx) {
    if !for_the_editor(e, ectx) {
        return;
    }
    let Some(data) = e.clipboard_data() else {
        return;
    };
    let html = data.get_data("text/html").unwrap_or_default();
    if html.trim().is_empty() {
        return;
    }
    let target = Target::now(ectx);
    let handle = target.editor.clone();
    let keys = figure_keys_in_html(handle.state().schema(), &html);
    if keys.is_empty() {
        return;
    }
    let payload = data.get_data(FIGURES_MIME).ok().filter(|p| !p.is_empty());
    let pasted = figure_store::with(|figures| figures.pasted_figures(&keys, payload.as_deref()));
    let figures = match pasted {
        // All held: a paste within this tab, which rinch makes as it is.
        Ok(figures) if figures.is_empty() => return,
        Ok(figures) => figures,
        Err(why) => {
            stop(e);
            target.notice.set(format!("Couldn't paste: {why}."));
            return;
        }
    };
    stop(e);
    let paste = Pending {
        content: PasteContent::new(data.get_data("text/plain").ok(), Some(html)),
        figures,
        anchor: handle.anchor_selection(),
        session: ectx.editor_session.get(),
        target,
    };
    spawn_local(async move { paste.finish(ectx).await });
}

/// Keep the event from rinch (and from the browser's own paste).
fn stop(e: &web_sys::ClipboardEvent) {
    e.prevent_default();
    e.stop_immediate_propagation();
}

/// A paste waiting on its figures' media check.
struct Pending {
    content: PasteContent,
    /// The figures to adopt, by the key the pasted html names them with.
    figures: Vec<(String, Block)>,
    /// Where the paste was aimed, followed through any edit made meanwhile.
    anchor: SelectionAnchor,
    /// The editor session it was made in.
    session: u64,
    /// The editor it was made in.
    target: Target,
}

impl Pending {
    /// Check the figures' media, then adopt them and make the paste; or say why not.
    async fn finish(self, ectx: EditorCtx) {
        let notice = self.target.notice;
        let media: BTreeSet<String> = self.figures.iter().flat_map(|(_, b)| media_of(b)).collect();
        for token in &media {
            match api::media_exists(token).await {
                Ok(true) => {}
                Ok(false) => {
                    notice.set(
                        "Couldn't paste: a picture in it isn't in this site's media library \
                         (it was copied from another site, or deleted since), so nothing was \
                         pasted. Upload the picture here first."
                            .to_owned(),
                    );
                    return;
                }
                Err(api::ApiError::Unauthorized) => {
                    ectx.auth.session_expired();
                    return;
                }
                Err(api::ApiError::Message(e)) => {
                    notice.set(format!(
                        "Couldn't paste: the pictures in it couldn't be checked ({e}), so \
                         nothing was pasted. Try again."
                    ));
                    return;
                }
            }
        }
        if !ectx.editor.is_alive() || ectx.editor_session.get() != self.session {
            notice.set(
                "The paste was cancelled: another entry was opened while its pictures were \
                 checked."
                    .to_owned(),
            );
            return;
        }
        if let Some(cell) = self.target.cell
            && !figure_store::is_open(cell)
        {
            ectx.notice.set(
                "The paste was cancelled: its cell editor was closed while its pictures were \
                 checked."
                    .to_owned(),
            );
            return;
        }
        let Some(at) = self.anchor.selection() else {
            notice.set(
                "Couldn't paste: the text it was aimed at changed while its pictures were \
                 checked. Paste it again."
                    .to_owned(),
            );
            return;
        };
        for (key, block) in self.figures {
            figure_store::adopt(key, block);
        }
        let handle: EditorHandle = self.target.editor;
        handle.set_selection(at);
        if !handle.paste(&self.content) {
            notice.set("Couldn't paste here: the editor refused the content.".to_owned());
        }
    }
}
