//! Getting a picture into the post body. The toolbar's "Insert image" button (the
//! OS file picker) and a picture pasted into or dropped on the editor (rinch's
//! `EditorHandle::on_image_input`) take ONE path:
//!
//! 1. The picture joins a queue, anchored (a rinch `SelectionAnchor`) at the place it
//!    was aimed: the selection when the button was pressed, the paste's selection,
//!    or the caret at the drop point. The anchor follows that place as the author
//!    keeps typing.
//! 2. An in-app popover under the image button asks for the head picture's alt text.
//! 3. Insert (or Enter) uploads it to the media library and places it at its anchor
//!    (`insert_image_at`: one undo step, and the author's caret stays theirs).
//!    Cancel, Escape or a click outside drops it without uploading anything.
//!
//! So the document only ever holds the server-issued `/media/{id}` URL — the one the
//! editor bridge maps back to a `media_id` on save — never the `data:` URL rinch
//! falls back to for a pasted bitmap when no `on_image_input` hook is registered.

use std::collections::VecDeque;

use rinch::prelude::*;
use rinch_web::{EditorHandle, ImageInput, SelectionAnchor};
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, api, focus_field};

/// The alt-text field's element id, so opening can move the keyboard into it.
const ALT_FIELD_ID: &str = "fp-image-alt";

/// A picture waiting for its alt text.
struct PendingImage {
    /// Its encoded bytes: the picked `File`, or the pasted/dropped bytes.
    file: web_sys::Blob,
    /// The upload's file name.
    name: String,
    /// Where it goes.
    anchor: SelectionAnchor,
    /// The editor document it was aimed into (`editor_session`): a result that
    /// resolves after the editor moved on must not land on the post now open.
    session: u64,
}

/// The file name for a picture that came without one: "image", with the extension
/// of its media type when that is one the editor recognizes.
pub(super) fn default_image_name(mime: &str) -> String {
    let ext = match mime {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/svg+xml" => ".svg",
        _ => "",
    };
    format!("image{ext}")
}

/// The popover's heading for the head picture: its name, and how many more wait.
pub(super) fn pending_heading(name: &str, waiting: usize) -> String {
    if waiting == 0 {
        name.to_owned()
    } else {
        format!("{name} (+{waiting} more)")
    }
}

/// `bytes` as a `Blob` of type `mime`, the multipart upload's file part.
fn blob_of(bytes: &[u8], mime: &str) -> Option<web_sys::Blob> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()
}

/// Open the OS image picker and hand the chosen file to `on_pick`.
///
/// The `<input type=file>` is created and `.click()`ed SYNCHRONOUSLY, so call this
/// from a trusted click handler: a browser opens a file dialog only within a user
/// gesture. The change handler is a one-shot `Closure::once_into_js`, freed when it
/// runs; a dialog the user cancels never fires it.
pub(super) fn open_image_picker(on_pick: impl FnOnce(web_sys::File) + 'static) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(input) = document
        .create_element("input")
        .ok()
        .and_then(|el| el.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return;
    };
    input.set_type("file");
    let _ = input.set_attribute("accept", "image/*");
    let picker = input.clone();
    let on_change = Closure::once_into_js(move || {
        if let Some(file) = picker.files().and_then(|files| files.get(0)) {
            on_pick(file);
        }
    });
    input.set_onchange(Some(on_change.unchecked_ref()));
    input.click();
}

/// Upload `image` with `alt` and place it at its anchor.
async fn upload_and_place(
    image: PendingImage,
    alt: String,
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    auth: AuthCtx,
) {
    // Don't store a picture whose place is already gone.
    if editor_session.get() != image.session || image.anchor.selection().is_none() {
        notice.set("The text this image was aimed at is gone \u{2014} insert it again.".to_owned());
        return;
    }
    let Ok(form) = web_sys::FormData::new() else {
        notice.set("Your browser blocked the upload form.".to_owned());
        return;
    };
    let _ = form.append_with_blob_and_filename("file", &image.file, &image.name);
    let _ = form.append_with_str("alt", &alt);

    let result = api::upload_media(form).await;
    // The editor moved to another document while we were uploading: don't touch it
    // (a 401 is auth-wide, so it still routes to login).
    if editor_session.get() != image.session {
        if let Err(api::ApiError::Unauthorized) = result {
            auth.session_expired();
        }
        return;
    }
    match result {
        Ok(resp) => {
            if !editor.get().insert_image_at(&image.anchor, &resp.url, &alt) {
                notice.set(
                    "Couldn't place the image \u{2014} the text it was aimed at changed. \
                     It is in the media library."
                        .to_owned(),
                );
            }
        }
        Err(api::ApiError::Unauthorized) => auth.session_expired(),
        Err(api::ApiError::Message(e)) => notice.set(format!("Image upload failed: {e}")),
    }
}

/// The toolbar's "Insert image" button plus the alt-text popover, and the editor's
/// paste/drop hook. Rendered inside the editor view, so the hook belongs to that view
/// and stops when it unmounts.
#[component]
pub(super) fn image_insert(
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    auth: AuthCtx,
) -> NodeHandle {
    let queue: Signal<VecDeque<PendingImage>> = Signal::new(VecDeque::new());
    let alt = Signal::new(String::new());

    let enqueue = move |image: PendingImage| {
        let was_empty = queue.with(VecDeque::is_empty);
        queue.update(|q| q.push_back(image));
        if was_empty {
            alt.set(String::new());
            focus_field(ALT_FIELD_ID);
        }
    };
    // Take the head picture off the queue, then move on to the next one or, with
    // none left, hand the keyboard back to the editor.
    let take_head = move || {
        let mut head = None;
        queue.update(|q| head = q.pop_front());
        if queue.with(VecDeque::is_empty) {
            editor.get().focus();
        } else {
            alt.set(String::new());
            focus_field(ALT_FIELD_ID);
        }
        head
    };

    editor.get().on_image_input(move |input: ImageInput| {
        let ImageInput {
            bytes,
            mime,
            name,
            anchor,
            ..
        } = input;
        match blob_of(&bytes, &mime) {
            Some(file) => enqueue(PendingImage {
                file,
                name: name.unwrap_or_else(|| default_image_name(&mime)),
                anchor,
                session: editor_session.get(),
            }),
            None => notice.set("Your browser couldn't read that image.".to_owned()),
        }
        // Answered later, through `insert_image_at`, once it is uploaded.
        None
    });

    let pick = move || {
        // Aimed where the selection is now, before the dialog takes focus.
        let anchor = editor.get().anchor_selection();
        let session = editor_session.get();
        open_image_picker(move |file| {
            // The OS dialog can outlive this editor view (the user navigates away
            // while it is open): its signals are freed then, and the pick is moot.
            if !queue.is_alive() {
                return;
            }
            enqueue(PendingImage {
                name: file.name(),
                file: file.into(),
                anchor,
                session,
            })
        });
    };
    let cancel = move || {
        take_head();
    };
    let insert = move || {
        let text = alt.get().trim().to_owned();
        if let Some(image) = take_head() {
            spawn_local(upload_and_place(
                image,
                text,
                editor,
                editor_session,
                notice,
                auth,
            ));
        }
    };

    rsx! {
        Popover {
            opened_fn: move || queue.with(|q| !q.is_empty()),
            onclose: cancel,
            position: "bottom-start",
            width: "22rem",
            PopoverTarget {
                button {
                    class: "tool", title: "Insert image",
                    aria-haspopup: "dialog",
                    onclick: pick,
                    "\u{25A6}"
                }
            }
            PopoverDropdown {
                div { class: "popform", role: "dialog", aria-label: "Insert image",
                    p { class: "popform__heading",
                        {move || queue.with(|q| {
                            q.front()
                                .map(|head| pending_heading(&head.name, q.len() - 1))
                                .unwrap_or_default()
                        })}
                    }
                    TextInput {
                        id: ALT_FIELD_ID,
                        label: "Alt text",
                        placeholder: "Describe it; leave empty if it is decorative",
                        autocomplete: "off",
                        value_fn: move || alt.get(),
                        oninput: move |v: String| alt.set(v),
                        onsubmit: insert,
                    }
                    div { class: "popform__actions",
                        span { class: "popform__spacer" }
                        button { class: "btn btn--quiet", style: "width:auto", onclick: cancel, "Cancel" }
                        button { class: "btn btn--primary", style: "width:auto", onclick: insert, "Insert" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{default_image_name, pending_heading};

    #[test]
    fn a_nameless_picture_is_named_by_its_type() {
        assert_eq!(default_image_name("image/png"), "image.png");
        assert_eq!(default_image_name("image/jpeg"), "image.jpg");
        assert_eq!(default_image_name("image/webp"), "image.webp");
        assert_eq!(default_image_name("image/x-unknown"), "image");
    }

    #[test]
    fn the_heading_counts_the_pictures_still_waiting() {
        assert_eq!(pending_heading("cat.jpg", 0), "cat.jpg");
        assert_eq!(pending_heading("cat.jpg", 2), "cat.jpg (+2 more)");
    }
}
