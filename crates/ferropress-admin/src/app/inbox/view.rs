//! The inbox's list (see the parent module for the state and the writes): the
//! masthead with the exports, the verdict tabs, the filters, the bulk bar, and a row
//! per submission. One submission open shows [`super::detail`] instead.

use rinch::prelude::*;

use super::super::Load;
use super::model::{self, Tab};
use super::{InboxScreen, subs};
use crate::api::{self, ExportFormat, Mark, SubmissionRow};

/// The whole inbox view.
#[component]
pub(in super::super) fn inbox_view(screen: InboxScreen) -> NodeHandle {
    let InboxScreen {
        open, error, done, ..
    } = screen;
    rsx! {
        div {
            if !error.get().is_empty() {
                div { class: "wrap",
                    div { class: "galley__state err", role: "alert", {move || error.get()} }
                }
            }
            for detail in open.get() {
                div { key: format!("{}:{}:{}", detail.row.uuid, detail.row.read, detail.row.verdict.as_str()),
                    {super::detail::submission_view(__scope, screen, detail.clone())}
                }
            }
            if open.with(Option::is_none) {
                {inbox_list(__scope, screen)}
            }
            if !done.get().is_empty() {
                div { class: "wrap",
                    div { class: "galley__state", role: "status", {move || done.get()} }
                }
            }
        }
    }
}

/// The masthead, tabs, filters and rows.
#[component]
fn inbox_list(screen: InboxScreen) -> NodeHandle {
    let InboxScreen {
        forms,
        tab,
        form,
        unread_only,
        from_day,
        to_day,
        find,
        rows,
        next_cursor,
        load,
        selected,
        ..
    } = screen;
    let counts = move || model::counts_for(&forms.get(), form.get().as_deref());
    let ready = move || load.get() == Load::Ready;
    let export = move |format: ExportFormat| api::export_url(format, &screen.filter());
    let form_title = move || {
        form.get().and_then(|uuid| {
            forms.with(|f| f.iter().find(|f| f.uuid == uuid).map(|f| f.title.clone()))
        })
    };
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here",
                        {move || match form_title() {
                            Some(title) => format!("Submissions to \u{201c}{title}\u{201d}"),
                            None => "Submissions".to_owned(),
                        }}
                    }
                    span { class: "masthead__spacer" }
                    span { class: "fminbox__exports",
                        if form.get().is_some() {
                            a { class: "btn", href: {move || export(ExportFormat::Csv)}, download: "", "Export CSV" }
                        }
                        a { class: "btn", href: {move || export(ExportFormat::Json)}, download: "", "Export JSON" }
                    }
                }
            }
            div { class: "wrap fminbox",
                div { class: "ltabs", role: "tablist", aria-label: "Submissions by verdict",
                    for each in Tab::ALL {
                        button { key: each.label(), r#type: "button", role: "tab",
                            aria-selected: move || if tab.get() == each { "true" } else { "false" },
                            onclick: move || screen.refilter(move || tab.set(each)),
                            {each.label()}
                            span { class: "n", {move || if ready() { each.count(counts()).to_string() } else { String::new() }} }
                        }
                    }
                }
                div { class: "fminbox__filters",
                    select { class: "select", aria-label: "Form",
                        oninput: move |v: String| screen.refilter(move || form.set((!v.is_empty()).then_some(v.clone()))),
                        option { value: "", selected: {move || form.get().is_none()}, "All forms" }
                        // Each use its own copy of the uuid: the attributes' closures
                        // each keep theirs.
                        for (key, value, mine, title) in forms.get().into_iter().map(|f| (f.uuid.clone(), f.uuid.clone(), f.uuid, f.title)) {
                            option { key: key, value: value,
                                selected: {|| form.get().as_deref() == Some(mine.as_str())},
                                {title}
                            }
                        }
                    }
                    select { class: "select", aria-label: "Read state",
                        oninput: move |v: String| screen.refilter(move || unread_only.set(v == "unread")),
                        option { value: "all", selected: {move || !unread_only.get()}, "Read and unread" }
                        option { value: "unread", selected: {move || unread_only.get()}, "Unread only" }
                    }
                    input { class: "search", r#type: "search",
                        placeholder: "Find a value, like an email address",
                        aria-label: "Find a value",
                        value: {move || find.get()},
                        oninput: move |v: String| find.set(v),
                        onkeydown: move |k: &KeyEventData| {
                            if k.key == "Enter" {
                                screen.refilter(move || screen.found.set(find.get()));
                                true
                            } else {
                                false
                            }
                        },
                    }
                    button { class: "btn", r#type: "button",
                        onclick: move || screen.refilter(move || screen.found.set(find.get())),
                        "Find"
                    }
                    label { class: "fminbox__day", "From"
                        input { r#type: "date", class: "select",
                            value: {move || from_day.get()},
                            oninput: move |v: String| screen.refilter(move || from_day.set(v.clone())),
                        }
                    }
                    label { class: "fminbox__day", "Until"
                        input { r#type: "date", class: "select",
                            value: {move || to_day.get()},
                            oninput: move |v: String| screen.refilter(move || to_day.set(v.clone())),
                        }
                    }
                }
                if form.get().is_none() {
                    p { class: "fminbox__note", "Choose a form to export its submissions as CSV, one column per field." }
                }
                if !selected.get().is_empty() {
                    div { class: "fmbulk", role: "group", aria-label: "With the ticked submissions",
                        span { {move || format!("{} ticked", subs(selected.get().len()))} }
                        button { class: "btn", r#type: "button", onclick: move || screen.mark_selected(Mark::Read), "Mark read" }
                        button { class: "btn", r#type: "button", onclick: move || screen.mark_selected(Mark::Unread), "Mark unread" }
                        if tab.get() == Tab::Spam {
                            button { class: "btn", r#type: "button", onclick: move || screen.mark_selected(Mark::NotSpam), "Not spam" }
                        }
                        if tab.get() != Tab::Spam {
                            button { class: "btn", r#type: "button", onclick: move || screen.mark_selected(Mark::Spam), "Spam" }
                        }
                        button { class: "btn btn--danger", r#type: "button", onclick: move || screen.delete_selected(), "Delete" }
                    }
                }
                if load.get() == Load::Loading {
                    div { class: "galley__state", "Loading\u{2026}" }
                }
                if ready() && rows.get().is_empty() {
                    div { class: "galley__state",
                        {move || match tab.get() {
                            Tab::Inbox => "Nothing here. What visitors send through your forms shows up here.",
                            Tab::Suspect => "No suspect submissions.",
                            Tab::Spam => "No spam.",
                        }}
                    }
                }
                if ready() && !rows.get().is_empty() {
                    table { class: "table",
                        thead {
                            tr {
                                th { class: "check",
                                    input { r#type: "checkbox", aria-label: "Tick every row shown",
                                        checked: {move || !rows.get().is_empty() && selected.get().len() == rows.get().len()},
                                        oninput: move |_: String| screen.toggle_all(),
                                    }
                                }
                                th { span { class: "sr-only", "Unread" } }
                                th { "Submission" }
                                th { class: "t-wide", "Form" }
                                th { "Sent" }
                            }
                        }
                        tbody {
                            for row in rows.get() {
                                tr { key: format!("{}:{}", row.uuid, row.read),
                                    class: "fminbox__row",
                                    data-unread: if row.read { "false" } else { "true" },
                                    {row_cells(__scope, screen, row.clone())}
                                }
                            }
                        }
                    }
                    div { class: "fmbulk fminbox__more",
                        span { {move || format!("{} shown", subs(rows.get().len()))} }
                        if next_cursor.get().is_some() {
                            button { class: "btn", r#type: "button", onclick: move || screen.more(), "Show more" }
                        }
                        span { class: "fmbulk__right",
                            button { class: "btn btn--danger", r#type: "button",
                                onclick: move || screen.delete_matching(),
                                "Delete all that match"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One submission's cells: its tick, unread dot, gist (opening it), form and age.
#[component]
fn row_cells(screen: InboxScreen, row: SubmissionRow) -> NodeHandle {
    let selected = screen.selected;
    let uuid = row.uuid.clone();
    let tick_uuid = row.uuid.clone();
    let ticked = {
        let uuid = row.uuid.clone();
        Memo::new(move || selected.with(|s| s.contains(&uuid)))
    };
    let gist = model::gist(&row.values);
    let gist_line = if gist.is_empty() {
        "(nothing filled in)".to_owned()
    } else {
        gist.join(" / ")
    };
    let cells: Vec<NodeHandle> = vec![
        rsx! {
            td { class: "check",
                input { r#type: "checkbox", aria-label: "Tick this submission",
                    checked: {move || ticked.get()},
                    oninput: move |_: String| screen.toggle(&tick_uuid),
                }
            }
        },
        rsx! { td { span { class: "fminbox__dot", aria-label: if row.read { "" } else { "Unread" } } } },
        rsx! {
            td { class: "fminbox__gist",
                button { class: "fmlist__title", r#type: "button",
                    onclick: move || screen.show(uuid.clone(), true),
                    {gist_line}
                }
            }
        },
        rsx! { td { class: "t-wide", {row.form.title.clone()} } },
        rsx! { td { {api::fmt_age(&row.created_at)} } },
    ];
    rsx! { {cells} }
}
