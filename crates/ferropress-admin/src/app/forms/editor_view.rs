//! The form editor (`View::FormEditor`): the post editor's frame, with the form's
//! title on the sheet, its fields and submit button as cards (`figure_card`'s
//! `form_field`), the "+" menu offering fields, and the settings panel beside it.

use rinch::prelude::*;
use rinch_web::{Editor, TabBehavior};

use super::super::cell_editor::{CellEditor, cell_editor_host};
use super::super::editor_screen::{BlockHover, block_handles};
use super::super::figure_card::{self, Body, Nesting};
use super::super::toolbar::{change_tick, editor_toolbar};
use super::super::{Icon, icon};
use super::FormsScreen;
use super::settings_panel::{PANEL_ID, settings_panel};

/// The whole form editor.
#[component]
pub(in super::super) fn form_editor_view(screen: FormsScreen) -> NodeHandle {
    let FormsScreen {
        title,
        saved,
        error,
        done,
        panel,
        saving,
        editor,
        editor_session,
        picker,
        auth,
        body,
        ..
    } = screen;
    let tick = change_tick(editor);
    let cells = CellEditor::new(picker, auth, Body::Form(body));
    figure_card::register(editor, picker, Nesting { cells, depth: 0 });
    let hover = BlockHover::main(Body::Form(body));
    let dirty = move || {
        tick.get();
        screen.is_dirty()
    };
    let state = Memo::new(move || {
        if saving.get() {
            "Saving\u{2026}"
        } else if saved.with(Option::is_none) {
            "New form, not saved"
        } else if dirty() {
            "Changes not saved"
        } else {
            "Saved"
        }
    });
    rsx! {
        div { class: "ed",
            div { class: "ed__work",
                div { class: "ed__top",
                    header { class: "masthead",
                        div { class: "masthead__bar",
                            button { class: "btn btn--quiet", r#type: "button",
                                onclick: move || screen.back_to_list(),
                                {icon(__scope, Icon::Back)}
                                "Forms"
                            }
                            span { class: "masthead__here", role: "status", {move || state.get()} }
                            span { class: "masthead__spacer" }
                            if saved.with(Option::is_some) {
                                button { class: "btn btn--quiet", r#type: "button",
                                    onclick: move || screen.submissions(),
                                    {move || saved.with(|s| match s {
                                        Some(d) if d.summary.counts.unread > 0 => format!("Submissions ({} new)", d.summary.counts.unread),
                                        _ => "Submissions".to_owned(),
                                    })}
                                }
                            }
                            button {
                                class: "btn btn--quiet ed__toggle",
                                r#type: "button",
                                aria-pressed: {move || if panel.get() { "true" } else { "false" }},
                                aria-controls: PANEL_ID,
                                title: {move || if panel.get() { "Hide settings" } else { "Show settings" }},
                                onclick: move || panel.update(|open| *open = !*open),
                                {icon(__scope, Icon::Panel)}
                                span { class: "btn-label", "Settings" }
                            }
                            button { class: "btn btn--primary", r#type: "button", style: "width:auto",
                                disabled: {move || saving.get()},
                                onclick: move || screen.save(),
                                {move || if saving.get() { "Saving\u{2026}" } else if saved.with(Option::is_none) { "Create form" } else { "Save" }}
                            }
                        }
                    }
                    {editor_toolbar(__scope, editor, tick, editor_session, error, auth, picker)}
                }
                if !error.get().is_empty() {
                    div { class: "editor__error", role: "alert", {move || error.get()} }
                }
                if !done.get().is_empty() {
                    div { class: "galley__state", role: "status", {move || done.get()} }
                }
                div { class: "sheet",
                    onmousemove: move || hover.track(),
                    onmouseleave: move || hover.leave(),
                    div { class: "sheet__col",
                        div { class: "sheet__title-wrap", data-value: {move || title.get()},
                            textarea {
                                class: "sheet__title",
                                rows: "1",
                                aria-label: "Form title",
                                value: {move || title.get()},
                                placeholder: "Untitled form",
                                spellcheck: "false",
                                oninput: move |v: String| title.set(v.replace(['\n', '\r'], " ")),
                                onkeydown: move |k: &KeyEventData| k.key == "Enter",
                            }
                        }
                        p { class: "fmhint",
                            "Write the form as a page: text, then its fields and a button. Add a field from the \u{201c}+\u{201d} beside a line. Saving puts the form live as it is, wherever it shows."
                        }
                        Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables,
                            {block_handles(__scope, editor, tick, editor_session, error, picker, hover)}
                        }
                    }
                }
            }
            {settings_panel(__scope, screen)}
            {cell_editor_host(__scope, cells, editor_session)}
        }
    }
}
