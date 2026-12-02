//! The editor's formatting toolbar. It is Ferropress's own markup over rinch's
//! `EditorHandle` command API; keyboard shortcuts, markdown input rules, text paste
//! and undo/redo are rinch's own and need nothing here. Pictures (the image button,
//! and a picture pasted or dropped) go through [`super::image_insert`].
//!
//! Buttons show their on-state (`is-on` + `aria-pressed`) for the selection: a
//! counter bumped by the editor's selection and document change callbacks is read by
//! each button's class closure, so they re-ask `is_mark_active`/`in_node_type` only
//! when something changed.

use rinch::prelude::*;
use rinch_web::EditorHandle;

use super::AuthCtx;
use super::image_insert::image_insert;
use super::link_popover::link_popover;
use super::media_picker::Picker;

/// `base`, plus `is-on` when `on`.
fn tool_class(base: &'static str, on: bool) -> String {
    if on {
        format!("{base} is-on")
    } else {
        base.to_owned()
    }
}

fn pressed(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

/// The toolbar for the editor in `editor`. Rendered inside the editor view, so the
/// change callbacks it registers belong to that view and stop when it unmounts.
#[component]
pub(super) fn editor_toolbar(
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    auth: AuthCtx,
    picker: Picker,
) -> NodeHandle {
    let tick = Signal::new(0u64);
    {
        let handle = editor.get();
        handle.on_selection_change(move |_| tick.update(|t| *t += 1));
        handle.on_change(move || tick.update(|t| *t += 1));
    }
    // Run a named command, then refresh the on-states: a mark toggled at a caret
    // changes neither the selection nor the document.
    let run = move |name: &'static str| {
        editor.get().command(name);
        tick.update(|t| *t += 1);
    };
    let mark_on = move |mark: &'static str| {
        tick.get();
        editor.get().is_mark_active(mark)
    };
    let block_on = move |node: &'static str| {
        tick.get();
        editor.get().in_node_type(node)
    };

    rsx! {
        div { class: "toolbar", role: "toolbar", aria-label: "Formatting",
            button {
                class: {move || tool_class("tool tool--i", mark_on("bold"))},
                aria-pressed: {move || pressed(mark_on("bold"))},
                title: "Bold", onclick: move || run("toggleBold"), b { "B" }
            }
            button {
                class: {move || tool_class("tool tool--i", mark_on("italic"))},
                aria-pressed: {move || pressed(mark_on("italic"))},
                title: "Italic", onclick: move || run("toggleItalic"), i { "I" }
            }
            button {
                class: {move || tool_class("tool tool--label", mark_on("underline"))},
                aria-pressed: {move || pressed(mark_on("underline"))},
                title: "Underline", style: "text-decoration:underline",
                onclick: move || run("toggleUnderline"), "U"
            }
            button {
                class: {move || tool_class("tool tool--label", mark_on("strike"))},
                aria-pressed: {move || pressed(mark_on("strike"))},
                title: "Strikethrough", style: "text-decoration:line-through",
                onclick: move || run("toggleStrike"), "S"
            }
            button {
                class: {move || tool_class("tool tool--label", mark_on("code"))},
                aria-pressed: {move || pressed(mark_on("code"))},
                title: "Inline code", onclick: move || run("toggleCode"), "</>"
            }
            {link_popover(__scope, editor, notice, tick)}
            span { class: "toolbar__sep" }
            button { class: "tool tool--label", title: "Heading 2", onclick: move || run("setHeading2"), "H2" }
            button { class: "tool tool--label", title: "Heading 3", onclick: move || run("setHeading3"), "H3" }
            span { class: "toolbar__sep" }
            button {
                class: {move || tool_class("tool", block_on("blockquote"))},
                aria-pressed: {move || pressed(block_on("blockquote"))},
                title: "Quote", onclick: move || run("wrapInBlockquote"), "\u{201C}"
            }
            button {
                class: {move || tool_class("tool", block_on("bullet_list"))},
                aria-pressed: {move || pressed(block_on("bullet_list"))},
                title: "Bulleted list", onclick: move || run("toggleBulletList"), "\u{2022}"
            }
            button {
                class: {move || tool_class("tool tool--label", block_on("code_block"))},
                aria-pressed: {move || pressed(block_on("code_block"))},
                title: "Code block", onclick: move || run("setCodeBlock"), "{ }"
            }
            span { class: "toolbar__sep" }
            {image_insert(__scope, editor, editor_session, notice, auth, picker)}
            span { class: "toolbar__spacer" }
            span { class: "toolbar__measure",
                span { class: "regmark", style: "font-size:.75rem", "\u{2295}" }
                "measure"
            }
        }
    }
}
