//! The Home screen's markup (`design/revamp/layout.html`, Home): two columns,
//! the lists on the left (Keep writing, Coming up, Waiting for you) and the
//! Quick draft and the site summary on the right; one column on a phone.

use rinch::prelude::*;

use super::content_rows::StatusTab;
use super::home::HomeScreen;
use super::home_model::{HomeItem, drafts, excerpt, site_lines, upcoming};
use super::icons::{Icon, icon};
use super::{Load, api};
use crate::api::CommentRow;

/// How much of a comment Home shows.
const EXCERPT_CHARS: usize = 160;

/// A comment's age ("2h ago"), empty if its date doesn't parse.
fn comment_age(rfc3339: &str) -> String {
    let ms = js_sys::Date::parse(rfc3339);
    if ms.is_nan() {
        String::new()
    } else {
        api::fmt_relative(Some(ms as i64))
    }
}

/// The line over a pending comment: who, on what, when.
fn comment_line(c: &CommentRow) -> String {
    let mut line = String::new();
    if let Some(on) = c.on.as_ref().filter(|on| !on.title.is_empty()) {
        line.push_str(&format!("on {}", on.title));
    }
    let age = comment_age(&c.created_at);
    if !age.is_empty() {
        if !line.is_empty() {
            line.push_str(", ");
        }
        line.push_str(&age);
    }
    line
}

/// One post in a Home list: its title opens it in the editor.
#[component]
fn home_item(home: HomeScreen, item: HomeItem) -> NodeHandle {
    let id = item.id;
    rsx! {
        li {
            div { class: "grow",
                button { class: "t-title", r#type: "button", onclick: move || home.open_post(id), {item.title.clone()} }
                span { class: "sub-line", {item.sub.clone()} }
            }
            span { class: item.pill_class, {item.status_label.clone()} }
        }
    }
}

/// One pending comment, with Approve.
#[component]
fn pending_item(home: HomeScreen, comment: CommentRow) -> NodeHandle {
    let id = comment.id;
    let author = if comment.author_name.trim().is_empty() {
        "Someone".to_owned()
    } else {
        comment.author_name.clone()
    };
    let approve_label = format!("Approve the comment from {author}");
    let line = comment_line(&comment);
    let body = excerpt(&comment.body, EXCERPT_CHARS);
    rsx! {
        li {
            div { class: "grow comment",
                span { class: "sub-line", b { {author.clone()} } " " {line} }
                p { {body} }
            }
            button {
                class: "btn btn--ghost",
                r#type: "button",
                aria-label: approve_label,
                disabled: move || home.approving.get().is_some(),
                onclick: move || home.approve(id),
                {move || if home.approving.get() == Some(id) { "Approving\u{2026}" } else { "Approve" }}
            }
        }
    }
}

/// The Home view.
#[component]
pub(super) fn home_view(home: HomeScreen) -> NodeHandle {
    let notice = home.editor.notice;
    let q = home.quick;
    let draft_items = Memo::new(move || drafts(&home.posts.get(), js_sys::Date::now() as i64));
    let upcoming_items = Memo::new(move || upcoming(&home.posts.get()));
    let ready = move || home.load.get() == Load::Ready;
    let pending_n = move || home.comments.counts.get().pending;

    rsx! {
        div {
            header { class: "masthead",
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Home" }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--primary btn--inline",
                        r#type: "button",
                        onclick: move || home.new_post(),
                        {icon(__scope, Icon::Plus)}
                        "New post"
                    }
                }
            }
            div { class: "wrap",
                if !notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
                }
                if home.load.get() == Load::Error {
                    div { class: "galley__state err", role: "alert",
                        "Your posts couldn't be loaded. Reload to try again."
                    }
                }
                div { class: "home",
                    div { class: "home__col",
                        section { class: "panel", aria-labelledby: "home-drafts",
                            div { class: "panel__head",
                                h2 { id: "home-drafts", "Keep writing" }
                                button { class: "panel__link", r#type: "button",
                                    onclick: move || home.open_list(StatusTab::Drafts),
                                    "All drafts"
                                }
                            }
                            if home.load.get() == Load::Loading {
                                p { class: "panel__empty", "Loading\u{2026}" }
                            }
                            if ready() && draft_items.get().is_empty() {
                                p { class: "panel__empty", "No drafts. Start one here or with New post." }
                            }
                            if ready() {
                                ul { class: "list",
                                    for item in draft_items.get() {
                                        {home_item(__scope, home, item.clone())}
                                    }
                                }
                            }
                        }
                        if ready() && !upcoming_items.get().is_empty() {
                            section { class: "panel", aria-labelledby: "home-upcoming",
                                div { class: "panel__head",
                                    h2 { id: "home-upcoming", "Coming up" }
                                    button { class: "panel__link", r#type: "button",
                                        onclick: move || home.open_list(StatusTab::Scheduled),
                                        "All scheduled"
                                    }
                                }
                                ul { class: "list",
                                    for item in upcoming_items.get() {
                                        {home_item(__scope, home, item.clone())}
                                    }
                                }
                            }
                        }
                        if home.moderates() && !home.pending.get().is_empty() {
                            section { class: "panel", aria-labelledby: "home-pending",
                                div { class: "panel__head",
                                    h2 { id: "home-pending",
                                        "Waiting for you"
                                        span { class: "panel__n", {move || pending_n().to_string()} }
                                    }
                                    button { class: "panel__link", r#type: "button",
                                        onclick: move || home.comments.open(),
                                        "All comments"
                                    }
                                }
                                ul { class: "list",
                                    for comment in home.pending.get() {
                                        {pending_item(__scope, home, comment.clone())}
                                    }
                                }
                            }
                        }
                    }
                    div { class: "home__col",
                        section { class: "panel", aria-labelledby: "home-quick",
                            div { class: "panel__head", h2 { id: "home-quick", "Quick draft" } }
                            div { class: "quick",
                                input {
                                    r#type: "text",
                                    placeholder: "Title",
                                    aria-label: "Draft title",
                                    value: move || q.title.get(),
                                    oninput: move |v: String| q.title.set(v),
                                }
                                textarea {
                                    placeholder: "What's on your mind?",
                                    aria-label: "Draft text",
                                    value: move || q.body.get(),
                                    oninput: move |v: String| q.body.set(v),
                                }
                                if !q.problem.get().is_empty() {
                                    p { class: "quick__problem", role: "alert", {move || q.problem.get()} }
                                }
                                div { class: "quick__foot",
                                    if let Some(id) = q.saved.get() {
                                        span { class: "quick__saved", role: "status",
                                            "Draft saved. "
                                            button { class: "panel__link", r#type: "button",
                                                onclick: move || home.open_post(id),
                                                "Edit it"
                                            }
                                        }
                                    }
                                    button {
                                        class: "btn btn--ghost",
                                        r#type: "button",
                                        disabled: move || q.busy.get(),
                                        onclick: move || home.save_quick_draft(),
                                        {move || if q.busy.get() { "Saving\u{2026}" } else { "Save draft" }}
                                    }
                                }
                            }
                        }
                        section { class: "panel", aria-labelledby: "home-site",
                            div { class: "panel__head", h2 { id: "home-site", "Your site" } }
                            dl { class: "site-state",
                                for (term, value) in site_lines(&home.posts.get(), home.pages_published.get()) {
                                    div { key: term,
                                        dt { {term} }
                                        dd { {value.clone()} }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
