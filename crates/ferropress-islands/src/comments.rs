//! The live-comments island: lists the approved comments for the current page
//! and accepts a new (pending) comment.
//!
//! Threading is rendered by flattening the tree into one keyed list with a
//! per-row depth, so a single reactive `for` (not nested loops) drives the DOM;
//! replies carry the `.fp-reply` rail. The compose form posts a top-level comment
//! (per-reply forms are a later refinement) and, on success, swaps itself for the
//! "awaiting moderation" confirmation.
//!
//! When the entry's comments are closed (the list response says so), the island still lists
//! its approved comments, and shows "Comments are closed." where the form would be. The form
//! waits for the list, so a closed page never flashes it. A comment refused because the
//! author closed comments after the page loaded swaps the form for the same line.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{self, CommentDto, NewComment, PostError, Target};

/// Load state of the comment thread.
#[derive(Clone, Copy, PartialEq)]
enum Load {
    Loading,
    Ready,
    Error,
}

/// What stands where a visitor would write a comment.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Compose {
    /// Nothing yet: the list, which says whether comments are open, is on its way.
    Waiting,
    /// The "Comments are closed." line.
    Closed,
    /// The "awaiting moderation" confirmation.
    Sent,
    Form,
}

/// Closed wins over everything. A failed list keeps the form: only the server's answers say a
/// thread is closed, so without one the island doesn't know, and hiding the form would take it
/// from every open page too. Posting to a thread that is closed after all is refused, and that
/// refusal clears `open`.
fn compose(load: Load, open: bool, submitted: bool) -> Compose {
    match (open, load, submitted) {
        (false, _, _) => Compose::Closed,
        (true, Load::Loading, _) => Compose::Waiting,
        (true, _, true) => Compose::Sent,
        (true, _, false) => Compose::Form,
    }
}

/// A display-ready comment row (presentation fields precomputed so the `rsx!`
/// `for` body stays purely declarative). `depth > 0` is a reply.
#[derive(Clone, PartialEq)]
struct Row {
    id: u64,
    depth: u32,
    name: String,
    /// Author link, or empty when the commenter gave no URL.
    url: String,
    date: String,
    body: String,
}

/// Flatten the comment list into render rows: each top-level comment followed by
/// its (one level of) replies, preserving the server's chronological order.
fn rows(all: &[CommentDto]) -> Vec<Row> {
    let mut out = Vec::with_capacity(all.len());
    let mut push = |c: &CommentDto, depth: u32| {
        out.push(Row {
            id: c.id,
            depth,
            name: if c.author_name.is_empty() {
                "Anonymous".to_owned()
            } else {
                c.author_name.clone()
            },
            url: c.author_url.clone().unwrap_or_default(),
            date: c.date.clone(),
            body: c.body.clone(),
        });
    };
    for top in all.iter().filter(|c| c.parent_id.is_none()) {
        push(top, 0);
        for reply in all.iter().filter(|c| c.parent_id == Some(top.id)) {
            push(reply, 1);
        }
    }
    out
}

/// CSS class for a row at the given depth (replies get the threading rail).
fn row_class(depth: u32) -> &'static str {
    if depth > 0 {
        "fp-comment fp-reply"
    } else {
        "fp-comment"
    }
}

/// One rendered comment. Extracted as a component so each row owns its strings
/// (the rinch idiom for per-item rendering — see the `TodoItem` pattern).
#[component]
fn CommentRow(depth: u32, name: String, url: String, date: String, body: String) -> NodeHandle {
    // The author link is fixed for the row's lifetime, so the choice is made once
    // in plain Rust rather than as a reactive rsx `if`.
    let author = if url.is_empty() {
        rsx! { span { class: "fp-author", {name} } }
    } else {
        rsx! { span { class: "fp-author", a { href: url, {name} } } }
    };
    rsx! {
        div { class: row_class(depth),
            div { class: "fp-comment-head",
                {author}
                span { class: "fp-time", {date} }
            }
            p { class: "fp-body", {body} }
        }
    }
}

/// The thread of `target`, the entry the page shows.
#[component]
pub fn comments_island(target: Target) -> NodeHandle {
    // The target lives in a Signal so it is `Copy` and can be read freely from the
    // nested reactive closures (form `onclick`, fetch) without moving an owned
    // String through an `Fn` boundary.
    let target = Signal::new(target);

    let comments = Signal::new(Vec::<CommentDto>::new());
    let load = Signal::new(Load::Loading);
    // Whether the entry takes new comments: open until the list, or a refused
    // post, says otherwise (see `compose`).
    let open = Signal::new(true);

    // Compose-form state.
    let name = Signal::new(String::new());
    let email = Signal::new(String::new());
    let body = Signal::new(String::new());
    let submitting = Signal::new(false);
    let submitted = Signal::new(false);
    let form_error = Signal::new(String::new());

    // Initial load.
    spawn_local(async move {
        match api::fetch_comments(&target.get()).await {
            Ok(thread) => {
                comments.set(thread.comments);
                open.set(thread.open);
                load.set(Load::Ready);
            }
            Err(_) => load.set(Load::Error),
        }
    });

    rsx! {
        section { class: "fp-island",
            h2 { class: "fp-h2",
                "Comments"
                span { class: "fp-count",
                    {move || match load.get() {
                        Load::Ready => comments.get().len().to_string(),
                        _ => String::new(),
                    }}
                }
            }

            if matches!(load.get(), Load::Loading) {
                p { class: "fp-state", "Loading comments…" }
            }
            if matches!(load.get(), Load::Error) {
                p { class: "fp-state err", "Comments are unavailable right now." }
            }

            div { class: "fp-thread",
                for row in rows(&comments.get()) {
                    CommentRow {
                        key: row.id,
                        depth: row.depth,
                        name: row.name,
                        url: row.url,
                        date: row.date,
                        body: row.body,
                    }
                }
            }

            if matches!(load.get(), Load::Ready) && open.get() && comments.get().is_empty() {
                p { class: "fp-state", "No comments yet — start the conversation." }
            }

            match compose(load.get(), open.get(), submitted.get()) {
                Compose::Waiting => "",
                Compose::Closed => p { class: "fp-closed", "Comments are closed." },
                Compose::Sent => div { class: "fp-confirm",
                    strong { "Thanks for your comment." }
                    "It's awaiting moderation and will appear once approved."
                },
                Compose::Form => div { class: "fp-form",
                    div { class: "fp-form-title", "Leave a comment" }
                    div { class: "fp-row",
                        div { class: "fp-field",
                            label { "Name" }
                            input {
                                class: "fp-input",
                                placeholder: "Your name",
                                oninput: move |v: String| name.set(v),
                            }
                        }
                        div { class: "fp-field",
                            label { "Email (optional)" }
                            input {
                                class: "fp-input",
                                placeholder: "you@example.com",
                                oninput: move |v: String| email.set(v),
                            }
                        }
                    }
                    div { class: "fp-field",
                        label { "Comment" }
                        textarea {
                            class: "fp-textarea",
                            placeholder: "Add to the discussion…",
                            oninput: move |v: String| body.set(v),
                        }
                    }
                    if !form_error.get().is_empty() {
                        p { class: "fp-state err", {move || form_error.get()} }
                    }
                    button {
                        class: "fp-btn",
                        // No reactive `disabled` attribute: an HTML boolean attr is
                        // "present = disabled" regardless of value, and rinch sets
                        // it from the stringified bool — so a re-entrancy guard in
                        // the handler + the label swap give the feedback instead.
                        onclick: move || {
                            if submitting.get() {
                                return;
                            }
                            let author = name.get().trim().to_owned();
                            let text = body.get().trim().to_owned();
                            if author.is_empty() || text.is_empty() {
                                form_error.set("Please add your name and a comment.".to_owned());
                                return;
                            }
                            let mail = email.get().trim().to_owned();
                            form_error.set(String::new());
                            submitting.set(true);
                            let entry = target.get();
                            spawn_local(async move {
                                let payload = NewComment {
                                    target: &entry,
                                    author_name: &author,
                                    author_email: if mail.is_empty() { None } else { Some(mail.as_str()) },
                                    body: &text,
                                };
                                match api::post_comment(&payload).await {
                                    Ok(()) => submitted.set(true),
                                    Err(PostError::Closed) => open.set(false),
                                    Err(PostError::Failed(_)) => form_error.set(
                                        "Sorry — your comment couldn't be posted. Please try again."
                                            .to_owned(),
                                    ),
                                }
                                submitting.set(false);
                            });
                        },
                        {move || if submitting.get() { "Posting…" } else { "Post comment" }}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CommentDto, Compose, Load, compose, rows};

    /// A closed thread never has a form, an open one waits for the list, and a list that
    /// can't be fetched leaves the form.
    #[test]
    fn the_form_shows_only_where_comments_are_not_known_to_be_closed() {
        for load in [Load::Loading, Load::Ready, Load::Error] {
            for submitted in [false, true] {
                assert_eq!(compose(load, false, submitted), Compose::Closed);
            }
        }
        assert_eq!(compose(Load::Loading, true, false), Compose::Waiting);
        assert_eq!(compose(Load::Ready, true, false), Compose::Form);
        assert_eq!(compose(Load::Error, true, false), Compose::Form);
        assert_eq!(compose(Load::Ready, true, true), Compose::Sent);
        assert_eq!(compose(Load::Error, true, true), Compose::Sent);
    }

    /// Each row prints the date the server sent, untouched, whatever the timestamp says.
    #[test]
    fn rows_show_the_servers_date() {
        let listed: Vec<CommentDto> = serde_json::from_value(serde_json::json!([
            {"id": 1, "author_name": "Ada", "body": "Late.", "date": "April 16, 2018",
             "created_at": "2018-04-17T01:51:00Z"},
            {"id": 2, "body": "Later.", "date": "17/04/2018", "parent_id": 1,
             "created_at": "2018-04-17T14:00:00Z"},
        ]))
        .expect("the API's JSON");
        let shown: Vec<(u32, String, String)> = rows(&listed)
            .into_iter()
            .map(|row| (row.depth, row.name, row.date))
            .collect();
        assert_eq!(
            shown,
            [
                (0, "Ada".to_owned(), "April 16, 2018".to_owned()),
                (1, "Anonymous".to_owned(), "17/04/2018".to_owned()),
            ]
        );
    }
}
