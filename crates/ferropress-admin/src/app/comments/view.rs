//! The Comments screen's markup: the status tabs with their counts, one row per
//! comment (who wrote it, what on, when, the text, its actions), and the pager.

use rinch::prelude::*;
use wasm_bindgen::JsValue;

use super::model::{
    actions_for, empty_text, is_web_url, page_count, pager_text, row_class, site_label,
    status_label, tab_class, waiting_text,
};
use super::{CommentsScreen, Load, api};
use api::{CommentRow, CommentStatus};

/// The whole Comments view.
#[component]
pub(in super::super) fn comments_view(screen: CommentsScreen) -> NodeHandle {
    let CommentsScreen {
        load,
        status,
        page,
        rows,
        total,
        counts,
        notice,
        ..
    } = screen;
    let tabs: Vec<NodeHandle> = CommentStatus::ALL
        .into_iter()
        .map(|s| status_tab(__scope, screen, s))
        .collect();
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Comments" }
                    span { class: "masthead__spacer" }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title", "Comments" }
                    span { class: "galley__count", {move || waiting_text(&counts.get())} }
                }
                ul { class: "cstatus", role: "list", {tabs} }
                if !notice.get().is_empty() {
                    div { class: "cnote", role: "alert", {move || notice.get()} }
                }
                if matches!(load.get(), Load::Loading) {
                    div { class: "galley__state", "Loading comments\u{2026}" }
                }
                if matches!(load.get(), Load::Error) {
                    div { class: "galley__state err", "Comments are unavailable right now." }
                }
                if matches!(load.get(), Load::Ready) && rows.get().is_empty() {
                    div { class: "cempty", {move || empty_text(status.get())} }
                }
                if matches!(load.get(), Load::Ready) && !rows.get().is_empty() {
                    ol { class: "clist", aria-label: "Comments",
                        for c in rows.get() {
                            let id = c.id;
                            let st = CommentStatus::parse(&c.status).unwrap_or_default();
                            li {
                                key: format!("{id}:{}", st.as_str()),
                                class: move || row_class(st, screen.busy.get() == Some(id)),
                                {comment_row(__scope, screen, c)}
                            }
                        }
                    }
                }
                if matches!(load.get(), Load::Ready) && page_count(total.get()) > 1 {
                    div { class: "cpager",
                        button {
                            class: "btn btn--ghost",
                            disabled: move || page.get() <= 1,
                            onclick: move || screen.go_to_page(page.get().saturating_sub(1)),
                            "Newer"
                        }
                        span { class: "cpager__where", {move || pager_text(page.get(), total.get())} }
                        button {
                            class: "btn btn--ghost",
                            disabled: move || page.get() >= page_count(total.get()),
                            onclick: move || screen.go_to_page(page.get() + 1),
                            "Older"
                        }
                    }
                }
            }
        }
    }
}

/// One status tab: its label and count; the shown one is current.
#[component]
fn status_tab(screen: CommentsScreen, s: CommentStatus) -> NodeHandle {
    let CommentsScreen { status, counts, .. } = screen;
    rsx! {
        li {
            button {
                class: move || tab_class(s, &counts.get()),
                aria-current: move || if status.get() == s { "true" } else { "false" },
                onclick: move || screen.select(s),
                {status_label(s)}
                span { class: "cstatus__n", {move || counts.get().of(s).to_string()} }
            }
        }
    }
}

/// A comment's row: the author column and the main column.
#[component]
fn comment_row(screen: CommentsScreen, c: CommentRow) -> NodeHandle {
    let status = CommentStatus::parse(&c.status).unwrap_or_default();
    let email = c.author_email.clone().map(|e| {
        let href = format!("mailto:{e}");
        rsx! { a { class: "crow__contact", href: href, {e} } }
    });
    let site = c.author_url.clone().map(|u| {
        if is_web_url(&u) {
            let label = site_label(&u);
            rsx! {
                a {
                    class: "crow__contact",
                    href: u,
                    rel: "nofollow noopener noreferrer",
                    target: "_blank",
                    {label}
                }
            }
        } else {
            rsx! { span { class: "crow__contact", {u} } }
        }
    });
    let on = c.on.clone().map(|t| {
        let title = if t.title.trim().is_empty() {
            "(untitled)".to_owned()
        } else {
            t.title.clone()
        };
        let target = match t.url.clone() {
            Some(url) => {
                rsx! { a { href: url, target: "_blank", rel: "noopener", {title.clone()} } }
            }
            // Unpublished: nothing public to link to.
            None => rsx! { span { {title.clone()} } },
        };
        rsx! { span { class: "crow__on", "On " {target} } }
    });
    let reply = c
        .parent_id
        .map(|_| rsx! { span { class: "tag tag--reply", "Reply" } });
    let (when, when_full) = dates(&c.created_at);
    let id = c.id;
    let buttons: Vec<NodeHandle> = actions_for(status)
        .into_iter()
        .map(|look| {
            let action = look.action;
            rsx! {
                button {
                    class: look.class,
                    disabled: move || screen.busy.get().is_some(),
                    onclick: move || screen.act(id, action),
                    {look.label}
                }
            }
        })
        .collect();
    let name = if c.author_name.trim().is_empty() {
        "Anonymous".to_owned()
    } else {
        c.author_name.clone()
    };
    rsx! {
        div { style: "display:contents",
            div { class: "crow__who",
                div { class: "crow__name", {name} }
                {email}
                {site}
            }
            div { class: "crow__main",
                div { class: "crow__meta",
                    {on}
                    {reply}
                    span { class: "crow__date", title: when_full, {when} }
                }
                p { class: "crow__body", {c.body.clone()} }
                div { class: "crow__actions", {buttons} }
            }
        }
    }
}

/// A comment's date as shown ("3h ago") and in full (the tooltip, in the viewer's
/// locale). Both empty for an unparseable date.
fn dates(rfc3339: &str) -> (String, String) {
    let ms = js_sys::Date::parse(rfc3339);
    if ms.is_nan() {
        return (String::new(), String::new());
    }
    let full = js_sys::Date::new(&JsValue::from_f64(ms))
        .to_locale_string("default", &JsValue::UNDEFINED)
        .into();
    (api::fmt_relative(Some(ms as i64)), full)
}
