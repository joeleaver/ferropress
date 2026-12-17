//! Getting a picture into the post body.
//!
//! The toolbar's "Insert image" button opens the media picker: an image already in
//! the library (with its alt text), or one uploaded from the picker's Upload tab
//! (with the alt text given there). The choice is placed where the selection was
//! when the button was pressed — a rinch `SelectionAnchor` that follows that place
//! as the author keeps typing.
//!
//! A picture pasted into or dropped on the editor (rinch's
//! `EditorHandle::on_image_input`) takes a shorter path, since it is already in hand:
//!
//! 1. It joins a queue, anchored at the paste's selection or the caret at the drop
//!    point.
//! 2. An in-app popover under the image button asks for the head picture's alt text.
//! 3. Insert (or Enter) uploads it to the media library and places it at its anchor
//!    (`insert_image_at`: one undo step, and the author's caret stays theirs).
//!    Cancel, Escape or a click outside drops it without uploading anything.
//!
//! Either way the picture goes in as a figure (`figure_card`): an image block the
//! author can then caption, align, link and size in place. So the document only
//! ever holds server-issued media — never the `data:` URL rinch falls back to for a
//! pasted bitmap when no `on_image_input` hook is registered.
//!
//! The "+" menu's Gallery starts a gallery the same way, from one picked image.

use std::collections::VecDeque;

use rinch::prelude::*;
use rinch_web::{EditorHandle, ImageInput, SelectionAnchor};
use wasm_bindgen_futures::spawn_local;

use ferropress_editor_bridge::figure_edit::{gallery_of, image_from_media_url};

use super::figure_card::insert_figure_at;
use super::media_picker::{Chosen, Picker};
use super::media_upload::{blob_of, upload_blob};
use super::{AuthCtx, Icon, api, focus_field, icon};
use ferropress_editor_bridge::figure_place::Placement;

/// The alt-text fields' element id prefix. Each toolbar has its own image insert (the
/// post's, and one per open cell editor), so each field gets its own id, numbered by
/// [`NEXT_ALT_FIELD`], so opening moves the keyboard into the right one.
const ALT_FIELD_ID: &str = "fp-image-alt";

static NEXT_ALT_FIELD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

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
    let result = upload_blob(&image.file, &image.name, &alt).await;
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
            let placed = image_from_media_url(&resp.url, &alt).is_some_and(|block| {
                insert_figure_at(&editor.get(), &image.anchor, block, Placement::Beside)
            });
            if !placed {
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

/// Where a picked picture goes: the selection as it was when the picker opened
/// (followed through later edits), in the editor session it was opened in, and how
/// it takes its place there.
struct Aim {
    anchor: SelectionAnchor,
    session: u64,
    placement: Placement,
}

impl Aim {
    /// Aimed where the selection is now, before the picker takes focus.
    fn now(editor: Signal<EditorHandle>, editor_session: Signal<u64>, placement: Placement) -> Aim {
        Aim {
            anchor: editor.get().anchor_selection(),
            session: editor_session.get(),
            placement,
        }
    }
}

/// Place an image chosen in the picker where `aim` points — alone, or as the first
/// image of a new `gallery` — unless the editor has moved to another document or
/// the text it was aimed at is gone.
fn place_chosen(
    chosen: &Chosen,
    gallery: bool,
    aim: &Aim,
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
) {
    if !editor.is_alive() || editor_session.get() != aim.session {
        return;
    }
    let placed = image_from_media_url(&chosen.url, &chosen.alt)
        .map(|image| {
            if gallery {
                gallery_of(vec![image])
            } else {
                image
            }
        })
        .is_some_and(|block| insert_figure_at(&editor.get(), &aim.anchor, block, aim.placement));
    if !placed {
        notice.set(
            "Couldn't place the image \u{2014} the text it was aimed at changed. It is in the media library; insert it again."
                .to_owned(),
        );
    }
}

/// Open the media picker for a picture to place where the selection is now: the
/// toolbar's image button ([`Placement::Beside`]), and the block handle's "+" menu
/// once it has opened an empty paragraph for it ([`Placement::ReplacingEmpty`]:
/// the picture takes that paragraph's place).
pub(super) fn pick_image(
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    picker: Picker,
    placement: Placement,
) {
    let aim = Aim::now(editor, editor_session, placement);
    picker.open(
        "Insert image",
        "Insert image",
        std::rc::Rc::new(move |chosen: Chosen| {
            place_chosen(&chosen, false, &aim, editor, editor_session, notice)
        }),
    );
}

/// Open the media picker for the first image of a new gallery, to go in place of
/// the empty paragraph the block handle's "+" menu has opened for it. More are
/// added from the gallery's own card.
pub(super) fn pick_gallery(
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    picker: Picker,
) {
    let aim = Aim::now(editor, editor_session, Placement::ReplacingEmpty);
    picker.open(
        "Start a gallery",
        "Insert gallery",
        std::rc::Rc::new(move |chosen: Chosen| {
            place_chosen(&chosen, true, &aim, editor, editor_session, notice)
        }),
    );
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
    picker: Picker,
) -> NodeHandle {
    let queue: Signal<VecDeque<PendingImage>> = Signal::new(VecDeque::new());
    let alt = Signal::new(String::new());
    let n = NEXT_ALT_FIELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // In a signal (which is Copy) so the closures below can each hold it.
    let alt_field = Signal::new(format!("{ALT_FIELD_ID}-{n}"));

    let enqueue = move |image: PendingImage| {
        let was_empty = queue.with(VecDeque::is_empty);
        queue.update(|q| q.push_back(image));
        if was_empty {
            alt.set(String::new());
            focus_field(&alt_field.get());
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
            focus_field(&alt_field.get());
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

    let pick = move || pick_image(editor, editor_session, notice, picker, Placement::Beside);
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
            // The button is near the row's end: the form keeps to the toolbar's edge.
            class: "tb__endpop",
            PopoverTarget {
                button {
                    class: "tool",
                    title: {move || if picker.can_upload() { "Insert image" } else { "Insert image (your role can\u{2019}t add images)" }},
                    aria-label: "Insert image",
                    aria-haspopup: "dialog",
                    // Choosing an image needs the media library (Author+).
                    disabled: {move || !picker.can_upload()},
                    onclick: pick,
                    {icon(__scope, Icon::Media)}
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
                        id: alt_field.get(),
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
