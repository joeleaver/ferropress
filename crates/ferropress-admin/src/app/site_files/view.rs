//! The Site files screen's view: the masthead, then the list, the upload form, or one
//! file's page (see the parent module for the state and the writes).

use ferropress_core::site_files::{FILE_FIELD, MAX_FILE_BYTES, PATH_FIELD};
use rinch::prelude::*;

use super::super::Load;
use super::super::media_upload::human_size;
use super::super::users_model::{field_error, general_error};
use super::model::{self, FIELDS};
use super::{Busy, Pane, SiteFilesScreen};
use crate::api::{self, SiteFileRow};

/// An instant in full, in the viewer's locale; `""` when absent.
fn full_date(ms: Option<i64>) -> String {
    ms.map(|ms| {
        js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64))
            .to_locale_string("default", &wasm_bindgen::JsValue::UNDEFINED)
            .into()
    })
    .unwrap_or_default()
}

/// `pick` of the managed file; `""` when there is none.
fn fact(managing: Signal<Option<SiteFileRow>>, pick: fn(&SiteFileRow) -> String) -> String {
    managing.with(|m| m.as_ref().map(pick).unwrap_or_default())
}

/// The whole Site files view.
#[component]
pub(in super::super) fn site_files_view(screen: SiteFilesScreen) -> NodeHandle {
    let SiteFilesScreen {
        pane,
        busy,
        done,
        managing,
        ..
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
                            "\u{2190} Site files"
                        }
                        span { class: "masthead__sep", "\u{00B7}" }
                    }
                    span { class: "masthead__here",
                        {move || match pane.get() {
                            Pane::List => "Site files".to_owned(),
                            Pane::Upload => "Upload a file".to_owned(),
                            Pane::Manage => managing.with(|m| m.as_ref().map(|m| m.path.clone()).unwrap_or_default()),
                        }}
                    }
                    span { class: "masthead__spacer" }
                    match pane.get() {
                        Pane::List => button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || screen.start_upload(),
                            "Upload a file"
                        },
                        Pane::Upload => button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || busy.get() != Busy::Idle},
                            onclick: move || screen.upload(),
                            {move || if busy.get() == Busy::Uploading { "Uploading\u{2026}" } else { "Upload" }}
                        },
                        Pane::Manage => a {
                            class: "btn btn--quiet",
                            href: {move || managing.with(|m| m.as_ref().map(|m| m.path.clone()).unwrap_or_default())},
                            target: "_blank",
                            rel: "noopener",
                            "Open on the site"
                        },
                    }
                }
            }
            div { class: {move || if pane.get() == Pane::List { "wrap" } else { "wrap formpage" }},
                if !done.get().is_empty() {
                    div { class: "galley__state", role: "status", {move || done.get()} }
                }
                match pane.get() {
                    Pane::List => div { {file_list(__scope, screen)} },
                    Pane::Upload => div { {upload_form(__scope, screen)} },
                    Pane::Manage => div { {manage_file(__scope, screen)} },
                }
            }
        }
    }
}

/// The list: one row per file; its path opens the file on the site, Manage its page.
#[component]
fn file_list(screen: SiteFilesScreen) -> NodeHandle {
    let SiteFilesScreen {
        list, load, error, ..
    } = screen;
    rsx! {
        div {
            p { class: "sfile__intro",
                "Files served exactly as you upload them, each at an address of its own: a standalone page such as /tool.html, its script, or /.well-known/security.txt. The theme isn\u{2019}t added. No post, page or redirect can use a file\u{2019}s address while the file is there."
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
                div { class: "sfile__empty",
                    "No site files yet. Upload one to serve it at an address of your choosing."
                }
            }
            if matches!(load.get(), Load::Ready) && !list.get().is_empty() {
                table { class: "table",
                    thead {
                        tr {
                            th { "Address" }
                            th { "Type" }
                            th { class: "t-num", "Size" }
                            th { class: "t-wide", "Changed" }
                            th { class: "t-actions", span { class: "sr-only", "Actions" } }
                        }
                    }
                    tbody {
                        for row in list.get() {
                            tr { key: row.id, {file_cells(__scope, screen, row.clone())} }
                        }
                    }
                }
                p { class: "tcount", {move || model::count_label(list.get().len())} }
            }
        }
    }
}

/// One file's cells: its address (a link to it on the site), type, size, last change,
/// and Manage.
#[component]
fn file_cells(screen: SiteFilesScreen, row: SiteFileRow) -> NodeHandle {
    let manage = {
        let r = row.clone();
        move || screen.start_manage(r.clone())
    };
    let href = row.path.clone();
    let shown = row.path.clone();
    let cells: Vec<NodeHandle> = vec![
        rsx! {
            td {
                a { class: "sfile__path", href: href, target: "_blank", rel: "noopener",
                    {shown}
                }
            }
        },
        rsx! {
            td { span { class: "stamp stamp--quiet", title: row.content_type.clone(), {model::type_label(&row.path)} } }
        },
        rsx! { td { class: "t-num sfile__size", {human_size(row.byte_size)} } },
        rsx! {
            td { class: "t-wide sfile__when", title: full_date(row.updated_at),
                {api::fmt_relative(row.updated_at)}
            }
        },
        rsx! {
            td { class: "t-actions",
                div { class: "t-row-actions",
                    button {
                        class: "btn btn--quiet",
                        aria-label: format!("Manage {}", row.path),
                        onclick: manage,
                        "Manage"
                    }
                }
            }
        },
    ];
    rsx! { {cells} }
}

/// The upload form: the file, its address, and (when a file is already there) whether
/// to replace it.
#[component]
fn upload_form(screen: SiteFilesScreen) -> NodeHandle {
    let SiteFilesScreen {
        error,
        busy,
        picked,
        path,
        replace,
        list,
        ..
    } = screen;
    let path_error = Memo::new(move || field_error(&error.get(), PATH_FIELD));
    let file_error = Memo::new(move || field_error(&error.get(), FILE_FIELD));
    // The file already served at the typed address, if any: the replace box shows then.
    let taken = Memo::new(move || {
        list.with(|rows| model::file_at(&path.get(), rows).map(|r| r.path.clone()))
    });
    rsx! {
        div {
            if !general_error(&error.get(), &FIELDS).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &FIELDS)}
                }
            }
            div { class: "panel panel--lead",
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "File" }
                    div { class: "setrow__control",
                        div { class: "sfile__pickrow",
                            button {
                                class: "btn btn--ghost",
                                disabled: {move || busy.get() != Busy::Idle},
                                onclick: move || screen.pick(),
                                {move || if picked.with(Option::is_some) { "Choose another file" } else { "Choose a file" }}
                            }
                            span { class: "sfile__picked",
                                {move || picked.with(|f| f.as_ref().map(|f| format!(
                                    "{} \u{00B7} {}", f.name(), human_size(f.size() as u64)
                                )).unwrap_or_default())}
                            }
                        }
                        if !file_error.get().is_empty() {
                            p { class: "sfile__err", role: "alert", {move || file_error.get()} }
                        }
                        p { class: "sfile__hint",
                            {format!(
                                "HTML, CSS, JavaScript, JSON, text, XML, images, fonts, PDF or WebAssembly, up to {}.",
                                human_size(MAX_FILE_BYTES as u64)
                            )}
                        }
                    }
                }
                div { class: "setrow",
                    div { class: "setrow__label", aria-hidden: "true", "Address" }
                    div { class: "setrow__control",
                        TextInput {
                            label: "Address",
                            class: "field__mono",
                            placeholder: "/tool.html",
                            spellcheck: false,
                            autocomplete: "off",
                            description: "Where the file is served on this site. It must end in the file\u{2019}s type (.html, .js, .png\u{2026}).",
                            error: {move || path_error.get()},
                            value_fn: move || path.get(),
                            oninput: move |v: String| screen.type_path(v),
                            onchange: move |_: String| screen.clear_error_on(PATH_FIELD),
                            onsubmit: move || screen.upload(),
                        }
                        if let Some(at) = taken.get() {
                            label { class: "sfile__replace",
                                input {
                                    r#type: "checkbox",
                                    checked: {move || replace.get()},
                                    disabled: {move || busy.get() != Busy::Idle},
                                    oninput: move |v: String| {
                                        replace.set(v == "true");
                                        screen.clear_error_on(PATH_FIELD);
                                    },
                                }
                                {format!(" Replace the file at {at} with this one")}
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One file's page: its facts, replace, and delete.
#[component]
fn manage_file(screen: SiteFilesScreen) -> NodeHandle {
    let SiteFilesScreen {
        error,
        busy,
        managing,
        ..
    } = screen;
    rsx! {
        div {
            if !general_error(&error.get(), &[]).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &[])}
                }
            }
            section { class: "panel panel--lead",
                h2 { class: "panel__title", "This file" }
                dl { class: "sfile__facts",
                    dt { "Type" }
                    dd { {move || fact(managing, |m| m.content_type.clone())} }
                    dt { "Size" }
                    dd { {move || fact(managing, |m| format!("{} ({} bytes)", human_size(m.byte_size), m.byte_size))} }
                    dt { "Uploaded" }
                    dd { {move || fact(managing, |m| full_date(m.created_at))} }
                    dt { "Changed" }
                    dd { {move || fact(managing, |m| full_date(m.updated_at))} }
                }
            }
            section { class: "panel",
                h2 { class: "panel__title", "Replace the file" }
                p { class: "panel__note",
                    {move || fact(managing, |m| format!("Choose the new file. Visitors get it at {} as soon as it\u{2019}s uploaded.", m.path))}
                }
                div { class: "panel__actions",
                    button {
                        class: "btn btn--primary", style: "width:auto",
                        disabled: {move || busy.get() != Busy::Idle},
                        onclick: move || screen.replace_managed(),
                        {move || if busy.get() == Busy::Uploading { "Replacing\u{2026}" } else { "Replace file" }}
                    }
                }
            }
            section { class: "panel",
                h2 { class: "panel__title", "Delete the file" }
                p { class: "panel__note",
                    {move || fact(managing, |m| format!("Visitors to {} will get \u{201C}not found\u{201D}, and the address is free for a post or page.", m.path))}
                }
                div { class: "panel__actions",
                    button {
                        class: "btn btn--danger",
                        disabled: {move || busy.get() != Busy::Idle},
                        onclick: move || screen.delete(),
                        {move || if busy.get() == Busy::Deleting { "Deleting\u{2026}" } else { "Delete file" }}
                    }
                }
            }
        }
    }
}
