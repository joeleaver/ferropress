//! The Redirects screen's view: the masthead, then the list, the new-redirect form,
//! or one redirect's editor (see the parent module for the state and the writes).

use ferropress_core::redirects::{FROM_FIELD, STATUS_FIELD, TO_FIELD};
use rinch::prelude::*;

use super::super::Load;
use super::super::users_model::{field_error, general_error};
use super::model::{self, FIELDS};
use super::{Busy, Pane, RedirectsScreen};
use crate::api::RedirectRow;

/// The whole Redirects view.
#[component]
pub(in super::super) fn redirects_view(screen: RedirectsScreen) -> NodeHandle {
    let RedirectsScreen {
        pane, busy, done, ..
    } = screen;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    if pane.get() != Pane::List {
                        button {
                            class: "btn btn--quiet",
                            onclick: move || screen.back_to_list(),
                            "\u{2190} Redirects"
                        }
                        span { class: "masthead__sep", "\u{00B7}" }
                    }
                    span { class: "masthead__here",
                        {move || match pane.get() {
                            Pane::List => "Redirects",
                            Pane::New => "New redirect",
                            Pane::Edit => "Edit redirect",
                        }}
                    }
                    span { class: "masthead__spacer" }
                    match pane.get() {
                        Pane::List => button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || screen.start_new(),
                            "Add redirect"
                        },
                        Pane::New => button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || busy.get() != Busy::Idle},
                            onclick: move || screen.save(),
                            {move || if busy.get() == Busy::Saving { "Adding\u{2026}" } else { "Add redirect" }}
                        },
                        // Offered only once the form differs from the redirect as saved.
                        Pane::Edit => button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || busy.get() != Busy::Idle || !screen.is_dirty()},
                            onclick: move || screen.save(),
                            {move || if busy.get() == Busy::Saving { "Saving\u{2026}" } else { "Save changes" }}
                        },
                    }
                }
            }
            match pane.get() {
                Pane::List => div { class: "wrap",
                    if !done.get().is_empty() {
                        div { class: "galley__state", role: "status", {move || done.get()} }
                    }
                    {redirect_list(__scope, screen)}
                },
                Pane::New => div { class: "wrap formpage",
                    {redirect_form(__scope, screen, false)}
                },
                Pane::Edit => div { class: "wrap formpage",
                    if !done.get().is_empty() {
                        div { class: "galley__state", role: "status", {move || done.get()} }
                    }
                    {redirect_form(__scope, screen, true)}
                },
            }
        }
    }
}

/// The list: one row per redirect; a click opens its editor.
#[component]
fn redirect_list(screen: RedirectsScreen) -> NodeHandle {
    let RedirectsScreen {
        list, load, error, ..
    } = screen;
    rsx! {
        div {
            p { class: "redir__intro",
                "Send visitors from an old address to a new one. Moving a post, page, category or tag adds one here for you (Automatic); a post or page created at its old address replaces it. One you add by hand stays until you delete it: no post or page can use its address."
            }
            if matches!(load.get(), Load::Loading) {
                div { class: "galley__state", "Loading\u{2026}" }
            }
            if matches!(load.get(), Load::Error) {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &[])}
                }
            }
            if matches!(load.get(), Load::Ready) && list.get().is_empty() {
                div { class: "redir__empty",
                    "No redirects yet. Add one to send an old address somewhere new."
                }
            }
            if matches!(load.get(), Load::Ready) && !list.get().is_empty() {
                table { class: "table",
                    thead {
                        tr {
                            th { "From \u{2192} to" }
                            th { class: "t-wide", "Made by" }
                            th { "Status" }
                            th { class: "t-actions", span { class: "sr-only", "Actions" } }
                        }
                    }
                    tbody {
                        for row in list.get() {
                            tr { key: row.id, {redirect_cells(__scope, screen, row.clone())} }
                        }
                    }
                }
                p { class: "tcount", {move || model::count_label(list.get().len())} }
            }
        }
    }
}

/// One redirect's cells: its route (opening the editor), who made it, its status,
/// and Edit.
#[component]
fn redirect_cells(screen: RedirectsScreen, row: RedirectRow) -> NodeHandle {
    let open = {
        let r = row.clone();
        move || screen.start_edit(r.clone())
    };
    let open_too = open.clone();
    let off_site = model::is_external(&row.to_path)
        .then(|| rsx! { span { class: "redir__off", "Other site" } });
    let cells: Vec<NodeHandle> = vec![
        rsx! {
            td {
                button { class: "redir__route", onclick: open,
                    span { class: "redir__from", {row.from_path.clone()} }
                    span { class: "redir__arrow", aria-label: "to", "\u{2192}" }
                    span { class: "redir__to", {row.to_path.clone()} }
                }
                {off_site}
            }
        },
        rsx! {
            td { class: "t-wide",
                span {
                    class: model::origin_class(row.origin),
                    title: row.origin.description(),
                    {row.origin.label()}
                }
            }
        },
        rsx! {
            td {
                span {
                    class: model::stamp_class(row.status_code),
                    title: model::stamp_title(row.status_code),
                    {row.status_code.to_string()}
                }
            }
        },
        rsx! {
            td { class: "t-actions",
                div { class: "t-row-actions",
                    button {
                        class: "btn btn--quiet",
                        aria-label: format!("Edit the redirect from {}", row.from_path),
                        onclick: open_too,
                        "Edit"
                    }
                }
            }
        },
    ];
    rsx! { {cells} }
}

/// The From / To / Status form (new or edit), and, when editing, delete.
#[component]
fn redirect_form(screen: RedirectsScreen, editing: bool) -> NodeHandle {
    let RedirectsScreen {
        error, busy, form, ..
    } = screen;
    // One memo per field: a field's input is rebuilt when its error changes, so
    // each must wake only for its own message, never for another field's (that
    // would take the caret out of the field being typed in).
    let from_error = Memo::new(move || field_error(&error.get(), FROM_FIELD));
    let to_error = Memo::new(move || field_error(&error.get(), TO_FIELD));
    let status_error = Memo::new(move || field_error(&error.get(), STATUS_FIELD));
    rsx! {
        div {
            if !general_error(&error.get(), &FIELDS).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &FIELDS)}
                }
            }
            div { class: "panel panel--lead",
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "From" }
                    div { class: "setrow__control",
                        TextInput {
                            label: "From",
                            class: "field__mono",
                            placeholder: "/old-page",
                            spellcheck: false,
                            autocomplete: "off",
                            description: "The old path on this site, starting with /. A trailing / doesn\u{2019}t matter.",
                            error: {move || from_error.get()},
                            value_fn: move || form.with(|f| f.from.clone()),
                            oninput: move |v: String| screen.edit(|f| f.from = v),
                            onchange: move |_: String| screen.committed(FROM_FIELD),
                            onsubmit: move || screen.save(),
                        }
                    }
                }
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "To" }
                    div { class: "setrow__control",
                        TextInput {
                            label: "To",
                            class: "field__mono",
                            placeholder: "/new-page",
                            spellcheck: false,
                            autocomplete: "off",
                            description: "A path on this site (/new-page) or a full https:// address.",
                            error: {move || to_error.get()},
                            value_fn: move || form.with(|f| f.to.clone()),
                            oninput: move |v: String| screen.edit(|f| f.to = v),
                            onchange: move |_: String| screen.committed(TO_FIELD),
                            onsubmit: move || screen.save(),
                        }
                    }
                }
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "Status" }
                    div { class: "setrow__control",
                        Select {
                            label: "Status",
                            data: model::status_options(),
                            description: "301 for a move that\u{2019}s for good; 302 or 307 while it\u{2019}s temporary.",
                            error: {move || status_error.get()},
                            value_fn: move || form.with(|f| f.status.clone()),
                            onchange: move |v: String| {
                                screen.edit(|f| f.status = v);
                                screen.committed(STATUS_FIELD);
                            },
                        }
                    }
                }
            }
            if editing {
                p { class: "panel__note redir__note",
                    {move || screen.editing.with(|e| e.as_ref()
                        .map(|e| model::origin_note(e.origin))
                        .unwrap_or_default())}
                }
            }
            if editing {
                section { class: "panel",
                    h2 { class: "panel__title", "Delete redirect" }
                    p { class: "panel__note",
                        {move || screen.editing.with(|e| e.as_ref().map(|e| format!(
                            "Visitors to {} will no longer be sent on.", e.from_path
                        )).unwrap_or_default())}
                    }
                    div { class: "panel__actions",
                        button {
                            class: "btn btn--danger",
                            disabled: {move || busy.get() != Busy::Idle},
                            onclick: move || screen.delete(),
                            {move || if busy.get() == Busy::Deleting { "Deleting\u{2026}" } else { "Delete redirect" }}
                        }
                    }
                }
            }
        }
    }
}
