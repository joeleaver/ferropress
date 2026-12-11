//! The editor's dialogs: publish (a message, the files that change against
//! live, the revision it makes), discard the draft, and add a file. Upload's
//! is with the rest of images and fonts, in [`super::upload`].

use rinch::prelude::*;

use super::super::files::count_files;
use super::super::shared::{arm_dialog, change_letter, delta, plate};
use super::upload::upload_dialog;
use super::{Dialog, EditorState};

/// Whichever dialog is open, over the editor.
#[component]
pub(super) fn editor_dialogs(state: EditorState) -> NodeHandle {
    let dialog = state.dialog;
    rsx! {
        div {
            match dialog.get() {
                Dialog::None => "",
                Dialog::Publish => div { class: "scrim", {publish_dialog(__scope, state)} },
                Dialog::Discard => div { class: "scrim", {discard_dialog(__scope, state)} },
                Dialog::NewFile => div { class: "scrim", {new_file_dialog(__scope, state)} },
                Dialog::Upload => div { class: "scrim", {upload_dialog(__scope, state)} },
            }
        }
    }
}

/// Close the open dialog, dropping a refused action's message: its Cancel, and
/// Escape (armed by [`arm_dialog`]).
fn close(action_error: Signal<String>, dialog: Signal<Dialog>) {
    action_error.set(String::new());
    dialog.set(Dialog::None);
}

/// The refused action's message inside a dialog.
#[component]
pub(super) fn dialog_error(message: Signal<String>) -> NodeHandle {
    rsx! {
        div {
            if !message.get().is_empty() {
                div { class: "errorbox", role: "alert", style: "margin-top:1rem",
                    strong { "That didn\u{2019}t work." }
                    p { {move || message.get()} }
                }
            }
        }
    }
}

/// Publish the draft: what changed, the files, and the revision it becomes.
#[component]
fn publish_dialog(state: EditorState) -> NodeHandle {
    let EditorState {
        publish_message,
        publish_diff,
        action_error,
        busy,
        dialog,
        ctx,
        ..
    } = state;
    let (head, live, from) = ctx.summary.with(|s| {
        let s = s.as_ref();
        (
            s.and_then(|s| s.head).unwrap_or(0),
            s.and_then(|s| s.live_revision),
            s.and_then(|s| s.draft.as_ref())
                .map_or(0, |d| d.from_revision),
        )
    });
    let next = head + 1;
    let author = ctx
        .me_user
        .with(|u| u.as_ref().map(|u| u.username.clone()))
        .unwrap_or_default();
    let parent = if from > 0 {
        format!(" \u{00B7} parent r{from}")
    } else {
        String::new()
    };
    let stays = match live {
        Some(n) => format!(
            "Goes live as soon as it passes validation. Revision {n} stays in history; you can revert to it."
        ),
        None => "Goes live as soon as it passes validation.".to_owned(),
    };
    // Cancel, and Escape wherever the focus is.
    let cancel = move || close(action_error, dialog);
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-pub-title",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-pub-title",
                    {format!("Publish revision {next} of {}", ctx.theme_name())}
                }
            }
            div { class: "dialog__body",
                div { class: "field",
                    label { r#for: "te-pub-msg", "What changed" }
                    textarea { class: "textarea", id: "te-pub-msg", rows: "2",
                        value: {move || publish_message.get()},
                        oninput: move |v: String| publish_message.set(v),
                    }
                }
                p { class: "field__label",
                    {move || {
                        let n = publish_diff.with(Vec::len);
                        match live {
                            Some(r) => format!("{} change against revision {r}", count_files(n)),
                            None => format!("{} in the first revision", count_files(n)),
                        }
                    }}
                }
                for file in publish_diff.get() {
                    div { key: file.path.clone(), class: "fileline",
                        {change_letter(__scope, file.status.clone())}
                        span { {file.path.clone()} }
                        {delta(__scope, file.patch.clone(), file.binary.clone())}
                    }
                }
                div { class: "result", style: "margin-top:1rem",
                    {plate(__scope, next, "plate")}
                    p { span { class: "tag src--admin", "Admin" } {format!(" \u{00B7} {author}{parent}")} }
                    p { {stays} }
                }
                {dialog_error(__scope, action_error)}
            }
            div { class: "dialog__foot",
                span { class: "muted", "Validation runs again on publish." }
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: cancel,
                    "Cancel"
                }
                button { class: "btn btn--primary", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.publish(),
                    {move || if busy.get() { "Publishing\u{2026}".to_owned() } else { format!("Publish revision {next}") }}
                }
            }
        }
    };
    arm_dialog(__scope, &root, cancel);
    root
}

/// Throw the draft away, for everyone editing the theme.
#[component]
fn discard_dialog(state: EditorState) -> NodeHandle {
    let EditorState {
        action_error,
        busy,
        dialog,
        ctx,
        ..
    } = state;
    let changed = ctx
        .summary
        .with(|s| {
            s.as_ref()
                .and_then(|s| s.draft.as_ref())
                .map(|d| d.changed_paths.clone())
        })
        .unwrap_or_default();
    let body = match changed.len() {
        0 => "The draft is thrown away for everyone editing this theme. Nothing live changes. This can\u{2019}t be undone.".to_owned(),
        n => format!(
            "Its {} ({}) {} thrown away for everyone editing this theme. Nothing live changes. This can\u{2019}t be undone.",
            if n == 1 { "changed file".to_owned() } else { format!("{n} changed files") },
            changed.join(", "),
            if n == 1 { "is" } else { "are" },
        ),
    };
    // Cancel, and Escape wherever the focus is.
    let cancel = move || close(action_error, dialog);
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-dis-title", style: "width:min(32rem,100%)",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-dis-title", {format!("Discard the draft of {}?", ctx.theme_name())} }
            }
            div { class: "dialog__body",
                p { style: "margin:0", {body} }
                {dialog_error(__scope, action_error)}
            }
            div { class: "dialog__foot",
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: cancel,
                    "Keep the draft"
                }
                button { class: "btn btn--danger", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.discard(),
                    "Discard the draft"
                }
            }
        }
    };
    arm_dialog(__scope, &root, cancel);
    root
}

/// Add an empty file to the draft, at the path typed.
#[component]
fn new_file_dialog(state: EditorState) -> NodeHandle {
    let EditorState {
        new_path,
        action_error,
        busy,
        dialog,
        ..
    } = state;
    // Cancel, and Escape wherever the focus is.
    let cancel = move || close(action_error, dialog);
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-new-title", style: "width:min(32rem,100%)",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-new-title", "Add a file" }
            }
            div { class: "dialog__body",
                div { class: "field",
                    label { r#for: "te-new-path", "Path in the theme" }
                    input { class: "input", id: "te-new-path", r#type: "text",
                        placeholder: "partials/footer.html",
                        value: {move || new_path.get()},
                        oninput: move |v: String| new_path.set(v),
                    }
                }
                p { class: "muted small", style: "margin:0", "The file starts empty, in the draft. Nothing goes live until you publish." }
                {dialog_error(__scope, action_error)}
            }
            div { class: "dialog__foot",
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: cancel,
                    "Cancel"
                }
                button { class: "btn btn--primary", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.create_file(),
                    "Add the file"
                }
            }
        }
    };
    arm_dialog(__scope, &root, cancel);
    root
}
