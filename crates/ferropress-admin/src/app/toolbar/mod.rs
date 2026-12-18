//! The editor's formatting toolbar: one quiet row under the top bar, aligned with
//! the text column (`design/revamp/editor.html`). It is Ferropress's own markup over
//! rinch's `EditorHandle` command API; keyboard shortcuts, markdown input rules, text
//! paste and undo history are rinch's own and need nothing here. Pictures (the image
//! button, and a picture pasted or dropped) go through [`super::image_insert`].
//!
//! The row reads: the block type (Paragraph, a heading, code), the theme's text sizes
//! ([`font_size`]), the marks, the text colour ([`color`]), the link;
//! the alignment of paragraphs and headings ([`text_align`]); then the lists, quote,
//! code block and image; undo and redo at the right.
//!
//! Buttons show their on-state (`is-on` + `aria-pressed`) for the selection: a
//! counter bumped by the editor's selection and document change callbacks is read by
//! each closure, so they re-ask `is_mark_active`/`in_node_type` only when something
//! changed.

use rinch::prelude::*;
use rinch_web::EditorHandle;

use super::cell_editor::CellEditor;
use super::image_insert::image_insert;
use super::link_popover::link_popover;
use super::{Icon, icon};

pub(super) mod color;
mod color_edit;
pub(super) mod font_size;
#[cfg(test)]
mod test_doc;
mod text_align;
mod text_attr;

/// The alignment buttons: the alignment each sets, its label, and its icon.
const ALIGNMENTS: [(&str, &str, Icon); 4] = [
    ("left", "Align left", Icon::AlignLeft),
    ("center", "Align centre", Icon::AlignCenter),
    ("right", "Align right", Icon::AlignRight),
    ("justify", "Justify", Icon::AlignJustify),
];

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

/// The block types the block menu offers: its option value, its label, and the
/// editor command that sets it.
const BLOCK_TYPES: [(&str, &str, &str); 6] = [
    ("p", "Paragraph", "setParagraph"),
    ("h1", "Heading 1", "setHeading1"),
    ("h2", "Heading 2", "setHeading2"),
    ("h3", "Heading 3", "setHeading3"),
    ("h4", "Heading 4", "setHeading4"),
    ("code", "Code block", "setCodeBlock"),
];

/// The block menu's value for the textblock at the caret, from its node type and
/// (for a heading) its level. Empty for a block the menu doesn't name (a heading 5
/// or 6 pasted in): the menu then shows its blank option rather than a wrong one.
fn block_value(type_name: &str, level: Option<i64>) -> &'static str {
    match (type_name, level) {
        ("paragraph", _) => "p",
        ("heading", Some(1)) => "h1",
        ("heading", Some(2)) => "h2",
        ("heading", Some(3)) => "h3",
        ("heading", Some(4)) => "h4",
        ("code_block", _) => "code",
        _ => "",
    }
}

/// The command a block menu value runs.
fn block_command(value: &str) -> Option<&'static str> {
    BLOCK_TYPES
        .iter()
        .find(|(v, _, _)| *v == value)
        .map(|(_, _, command)| *command)
}

/// The block menu's value for the caret in `handle`'s document.
fn block_value_now(handle: &EditorHandle) -> &'static str {
    let doc = handle.doc();
    let Ok(at) = doc.resolve(handle.selection().head()) else {
        return "";
    };
    let block = at.parent();
    block_value(block.type_name(), block.attrs().get_int("level"))
}

/// A counter bumped by every selection and document change of the editor in
/// `editor`, for the toolbar's on-states and the foot line's word count. The editor
/// keeps ONE callback of each kind, so the view registers them here once and shares
/// the counter. Called while the editor view renders, so the callbacks belong to
/// that view and stop when it unmounts.
///
/// Loading a document (`load_doc`) fires neither callback. Readers are right on
/// first paint only because the entry is loaded before the view mounts; anything
/// that loads a document into a view already showing must bump the counter itself.
pub(super) fn change_tick(editor: Signal<EditorHandle>) -> Signal<u64> {
    let tick = Signal::new(0u64);
    let handle = editor.get();
    handle.on_selection_change(move |_| tick.update(|t| *t += 1));
    handle.on_change(move || tick.update(|t| *t += 1));
    tick
}

/// The toolbar for the editor in `editor`; `tick` is its [`change_tick`], and `cells` the
/// view it belongs to (its login, media picker and theme sizes).
#[component]
pub(super) fn editor_toolbar(
    editor: Signal<EditorHandle>,
    tick: Signal<u64>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    cells: CellEditor,
) -> NodeHandle {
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
    let can = move |command: &'static str| {
        tick.get();
        editor.get().can_run(command)
    };
    let aligned = move |align: &'static str| {
        tick.get();
        let handle = editor.get();
        text_align::is_aligned(&handle.doc(), &handle.selection(), align)
    };
    let can_align = move || {
        tick.get();
        let handle = editor.get();
        text_align::can_align(&handle.doc(), &handle.selection())
    };
    // Set (or, when already on, take off) an alignment as one undoable step, and
    // hand the keyboard back to the text.
    let press_align = move |align: &'static str| {
        let handle = editor.get();
        handle.update(|state| text_align::align(state, align));
        tick.update(|t| *t += 1);
        handle.focus();
    };

    rsx! {
        div { class: "tb", role: "toolbar", aria-label: "Formatting",
            div { class: "tb__row",
                // The block type of the line the caret is in. Choosing one sets it
                // and hands the keyboard back to the text.
                select {
                    class: "blocktype",
                    aria-label: "Block type",
                    value: {move || {
                        tick.get();
                        block_value_now(&editor.get())
                    }},
                    onchange: move |v: String| {
                        if let Some(command) = block_command(&v) {
                            run(command);
                        }
                        editor.get().focus();
                    },
                    option { value: "", disabled: true, hidden: true, "Block type" }
                    for (value, label, _) in BLOCK_TYPES {
                        option { key: value, value: value, {label} }
                    }
                }
                {font_size::size_menu(__scope, editor, tick, cells.sizes)}
                span { class: "tb__sep" }
                button {
                    class: {move || tool_class("tool", mark_on("bold"))},
                    aria-pressed: {move || pressed(mark_on("bold"))},
                    title: "Bold (Ctrl+B)", aria-label: "Bold",
                    onclick: move || run("toggleBold"), b { "B" }
                }
                button {
                    class: {move || tool_class("tool tool--italic", mark_on("italic"))},
                    aria-pressed: {move || pressed(mark_on("italic"))},
                    title: "Italic (Ctrl+I)", aria-label: "Italic",
                    onclick: move || run("toggleItalic"), i { "I" }
                }
                button {
                    class: {move || tool_class("tool", mark_on("underline"))},
                    aria-pressed: {move || pressed(mark_on("underline"))},
                    title: "Underline (Ctrl+U)", aria-label: "Underline",
                    onclick: move || run("toggleUnderline"), u { "U" }
                }
                button {
                    class: {move || tool_class("tool", mark_on("strike"))},
                    aria-pressed: {move || pressed(mark_on("strike"))},
                    title: "Strikethrough", aria-label: "Strikethrough",
                    onclick: move || run("toggleStrike"), s { "S" }
                }
                button {
                    class: {move || tool_class("tool", mark_on("code"))},
                    aria-pressed: {move || pressed(mark_on("code"))},
                    title: "Inline code", aria-label: "Inline code",
                    onclick: move || run("toggleCode"),
                    {icon(__scope, Icon::Code)}
                }
                {color::color_menu(__scope, editor, tick, cells.colors)}
                {link_popover(__scope, editor, notice, tick)}
                span { class: "tb__sep" }
                // The theme's own alignment shows none pressed; pressing the one that
                // is on goes back to it. Disabled where nothing takes an alignment
                // (a quote, a code block).
                for (align, label, which) in ALIGNMENTS {
                    button {
                        key: align,
                        class: {move || tool_class("tool", aligned(align))},
                        aria-pressed: {move || pressed(aligned(align))},
                        disabled: {move || !can_align()},
                        title: label, aria-label: label,
                        onclick: move || press_align(align),
                        {icon(__scope, which)}
                    }
                }
                span { class: "tb__sep" }
                button {
                    class: {move || tool_class("tool", block_on("bullet_list"))},
                    aria-pressed: {move || pressed(block_on("bullet_list"))},
                    title: "Bulleted list", aria-label: "Bulleted list",
                    onclick: move || run("toggleBulletList"),
                    {icon(__scope, Icon::BulletList)}
                }
                button {
                    class: {move || tool_class("tool", block_on("ordered_list"))},
                    aria-pressed: {move || pressed(block_on("ordered_list"))},
                    title: "Numbered list", aria-label: "Numbered list",
                    onclick: move || run("toggleOrderedList"),
                    {icon(__scope, Icon::NumberedList)}
                }
                button {
                    class: {move || tool_class("tool", block_on("blockquote"))},
                    aria-pressed: {move || pressed(block_on("blockquote"))},
                    title: "Quote", aria-label: "Quote",
                    onclick: move || run("wrapInBlockquote"),
                    {icon(__scope, Icon::Quote)}
                }
                button {
                    class: {move || tool_class("tool tool--mono", block_on("code_block"))},
                    aria-pressed: {move || pressed(block_on("code_block"))},
                    title: "Code block", aria-label: "Code block",
                    onclick: move || run("setCodeBlock"), "{ }"
                }
                {image_insert(__scope, editor, editor_session, notice, cells.auth, cells.picker)}
                div { class: "tb__right",
                    button {
                        class: "tool",
                        title: "Undo (Ctrl+Z)", aria-label: "Undo",
                        disabled: {move || !can("undo")},
                        onclick: move || run("undo"),
                        {icon(__scope, Icon::Undo)}
                    }
                    button {
                        class: "tool",
                        title: "Redo (Ctrl+Y)", aria-label: "Redo",
                        disabled: {move || !can("redo")},
                        onclick: move || run("redo"),
                        {icon(__scope, Icon::Redo)}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_menu_names_the_block_at_the_caret() {
        assert_eq!(block_value("paragraph", None), "p");
        assert_eq!(block_value("heading", Some(2)), "h2");
        assert_eq!(block_value("heading", Some(4)), "h4");
        assert_eq!(block_value("code_block", None), "code");
        // Blocks the menu doesn't offer show its blank option, never a wrong one.
        assert_eq!(block_value("heading", Some(5)), "");
        assert_eq!(block_value("heading", None), "");
        assert_eq!(block_value("table_cell", None), "");
    }

    #[test]
    fn every_block_menu_value_runs_its_command_and_reads_back() {
        for (value, _, command) in BLOCK_TYPES {
            assert_eq!(block_command(value), Some(command));
        }
        assert_eq!(block_command(""), None);
        assert_eq!(block_command("h6"), None);
        // What a heading command sets, the menu reads back as that value.
        for level in 1..=4 {
            let value = block_value("heading", Some(level));
            assert_eq!(
                block_command(value),
                Some(format!("setHeading{level}")).as_deref()
            );
        }
    }
}
