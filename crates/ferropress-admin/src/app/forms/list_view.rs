//! The forms list (`View::Forms`): the masthead with New form, the All and Trash
//! tabs, and a row per form with its status, submissions, where it shows and its
//! actions (see the parent module for the state and the writes).

use ferropress_core::forms::FormStatus;
use rinch::prelude::*;

use super::super::Load;
use super::{FormsScreen, Tab, model};
use crate::api::{self, FormMove, FormSummary};

/// The whole list view.
#[component]
pub(in super::super) fn forms_view(screen: FormsScreen) -> NodeHandle {
    let FormsScreen {
        forms,
        trash,
        load,
        tab,
        error,
        done,
        inbox,
        ..
    } = screen;
    let shown = move || -> Vec<FormSummary> {
        match tab.get() {
            Tab::All => forms.get(),
            Tab::Trash => trash.get(),
        }
    };
    let ready = move || load.get() == Load::Ready;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Forms" }
                    span { class: "masthead__spacer" }
                    button { class: "btn", r#type: "button", style: "width:auto",
                        onclick: move || inbox.open_for(None),
                        "Submissions"
                    }
                    button { class: "btn btn--primary", r#type: "button", style: "width:auto",
                        onclick: move || screen.start_new(),
                        "New form"
                    }
                }
            }
            div { class: "wrap",
                if !error.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || error.get()} }
                }
                if !done.get().is_empty() {
                    div { class: "galley__state", role: "status", {move || done.get()} }
                }
                div { class: "ltabs", role: "tablist", aria-label: "Forms",
                    button { r#type: "button", role: "tab",
                        aria-selected: move || if tab.get() == Tab::All { "true" } else { "false" },
                        onclick: move || screen.show_tab(Tab::All),
                        "All"
                        span { class: "n", {move || if ready() { forms.get().len().to_string() } else { String::new() }} }
                    }
                    button { r#type: "button", role: "tab",
                        aria-selected: move || if tab.get() == Tab::Trash { "true" } else { "false" },
                        onclick: move || screen.show_tab(Tab::Trash),
                        "Trash"
                        span { class: "n", {move || if ready() { trash.get().len().to_string() } else { String::new() }} }
                    }
                }
                if load.get() == Load::Loading {
                    div { class: "galley__state", "Loading\u{2026}" }
                }
                if ready() && shown().is_empty() {
                    div { class: "galley__state",
                        {move || match tab.get() {
                            Tab::All => "No forms yet. A form collects what visitors send you: make one, then add it to a post or page from the \u{201c}+\u{201d} menu.",
                            Tab::Trash => "The trash is empty.",
                        }}
                    }
                }
                if ready() && !shown().is_empty() {
                    table { class: "table",
                        thead {
                            tr {
                                th { "Title" }
                                th { "Status" }
                                th { "Submissions" }
                                th { class: "t-wide", "Shown on" }
                                th { "Updated" }
                                th { class: "t-actions", span { class: "sr-only", "Actions" } }
                            }
                        }
                        tbody {
                            for form in shown() {
                                tr { key: row_key(form),
                                    {form_cells(__scope, screen, FormSummary::clone(&form))}
                                }
                            }
                        }
                    }
                    p { class: "tcount", {move || model::count(shown().len(), "form", "forms")} }
                }
            }
        }
    }
}

/// One form's cells.
#[component]
fn form_cells(screen: FormsScreen, form: FormSummary) -> NodeHandle {
    let trashed = form.trashed_at.is_some();
    let uuid = form.uuid.clone();
    let open = move || screen.edit(uuid.clone());
    let (stamp, word) = match form.status {
        FormStatus::Open => ("stamp stamp--open", "Open"),
        FormStatus::Closed => ("stamp stamp--closed", "Closed"),
    };
    let counts = form.counts;
    let unread = (counts.unread > 0).then(|| {
        rsx! { b { {format!("{} new", counts.unread)} } }
    });
    let title: NodeHandle = if trashed {
        rsx! { span { class: "fmlist__title", {form.title.clone()} } }
    } else {
        rsx! { button { class: "fmlist__title", r#type: "button", onclick: open, {form.title.clone()} } }
    };
    let actions: NodeHandle = if trashed {
        let (restore, delete) = (form.clone(), form.clone());
        rsx! {
            span { class: "t-row-actions",
                button { class: "figcard__link", r#type: "button",
                    onclick: move || screen.move_to(restore.clone(), FormMove::Restore),
                    "Restore"
                }
                " "
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    onclick: move || screen.delete(delete.clone()),
                    "Delete for good"
                }
            }
        }
    } else {
        let (copy, bin) = (form.clone(), form.clone());
        rsx! {
            span { class: "t-row-actions",
                button { class: "figcard__link", r#type: "button",
                    onclick: move || screen.duplicate(copy.clone()),
                    "Copy"
                }
                " "
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    onclick: move || screen.move_to(bin.clone(), FormMove::Trash),
                    "Trash"
                }
            }
        }
    };
    let inbox = screen.inbox;
    let for_inbox = form.uuid.clone();
    let cells: Vec<NodeHandle> = vec![
        rsx! { td { {title} } },
        rsx! { td { span { class: stamp, {word} } } },
        rsx! {
            td {
                button { class: "fmlist__title fmlist__count", r#type: "button",
                    title: "Show these submissions",
                    onclick: move || inbox.open_for(Some(for_inbox.clone())),
                    {counts.total.to_string()}
                    {unread}
                }
            }
        },
        rsx! { td { class: "fmlist__where t-wide", {model::shown_on(&form.embedded_in)} } },
        rsx! { td { {api::fmt_age(&form.updated_at)} } },
        rsx! { td { class: "t-actions", {actions} } },
    ];
    rsx! { {cells} }
}

/// A row's key: a form saved again is drawn again.
fn row_key(form: &FormSummary) -> String {
    format!("{}:{}", form.uuid, form.rev)
}
