//! Modified against files: the markup. The heading and the Live/Draft choice,
//! the reset banner, one row per differing path (its diff on demand), and the
//! empty, loading and error states.

use rinch::prelude::*;

use super::super::super::Load;
use super::super::diff_view::diff_body;
use super::super::route::ThemeRoute;
use super::super::shared::{change_letter, delta, error_box, skeleton_rows, theme_masthead};
use super::super::timeline::short_hash;
use super::{ModifiedState, Row, done_text, heading, reset_label, what_text};
use crate::api::themes::At;

/// The screen.
#[component]
pub(in super::super) fn modified_view(state: ModifiedState) -> NodeHandle {
    let ModifiedState {
        load,
        error,
        rows,
        ctx,
        ..
    } = state;
    let id = ctx.theme_id();
    rsx! {
        div {
            {theme_masthead(__scope, ctx, "Modified against files", vec![
                ThemeRoute::Edit(id.clone()),
                ThemeRoute::History(id.clone()),
                ThemeRoute::Export(id),
            ])}
            main { class: "wrap",
                {modified_head(__scope, state)}
                match load.get() {
                    Load::Loading => div {
                        {skeleton_rows(__scope, "fitem", "Comparing with the files")}
                    },
                    Load::Error => div {
                        {error_box(__scope, "The comparison didn\u{2019}t load.", error, Callback::new(move || state.reload()))}
                    },
                    Load::Ready => div {
                        if ctx.store_owned() {
                            {no_files(__scope, state)}
                        } else if rows.with(Vec::is_empty) {
                            {nothing_differs(__scope, state)}
                        } else {
                            div {
                                {banners(__scope, state)}
                                div { class: "flist",
                                    for row in rows.get() {
                                        div { key: row.file.path.clone(),
                                            {file_row(__scope, state, row.clone())}
                                        }
                                    }
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

/// What differs and from which files (one summary line, the page bar already
/// names the screen), and the Live/Draft choice.
#[component]
fn modified_head(state: ModifiedState) -> NodeHandle {
    let ModifiedState {
        load,
        rows,
        against,
        ctx,
        ..
    } = state;
    let title = Memo::new(move || match load.get() {
        Load::Ready if ctx.store_owned() => "No files to compare with".to_owned(),
        Load::Ready => heading(rows.with(Vec::len)),
        _ => "Modified against files".to_owned(),
    });
    let sub = Memo::new(move || {
        ctx.summary.with(|s| {
            let Some(s) = s.as_ref() else {
                return String::new();
            };
            match &s.base {
                Some(base) => format!("{}\u{2019}s files: tree {}", s.name, short_hash(&base.hash)),
                None => format!("{} has no files of its own to compare with.", s.name),
            }
        })
    });
    let live = move || {
        ctx.summary
            .with(|s| s.as_ref().and_then(|s| s.live_revision).unwrap_or(0))
    };
    let has_draft = move || {
        ctx.summary
            .with(|s| s.as_ref().is_some_and(|s| s.draft.is_some()))
    };
    rsx! {
        div { class: "te-head",
            p { class: "te-lede",
                strong { {move || title.get()} }
                " "
                {move || sub.get()}
            }
            div { class: "te-head__actions",
                // A store-owned theme has no files to compare live or a draft with.
                if !ctx.store_owned() {
                    div { class: "choice", role: "group", aria-label: "Compare",
                        button { r#type: "button",
                            aria-pressed: {move || (against.get() == At::Live).to_string()},
                            onclick: move || state.compare_with(At::Live),
                            {move || format!("Live, r{}", live())}
                        }
                        button { r#type: "button",
                            aria-pressed: {move || (against.get() == At::Draft).to_string()},
                            disabled: {move || !has_draft()},
                            title: {move || if has_draft() { "" } else { "No draft is open" }},
                            onclick: move || state.compare_with(At::Draft),
                            "Draft"
                        }
                    }
                }
            }
        }
    }
}

/// The reset explanation (with "Reset all"), the banner after a reset, and a
/// refused action's message.
#[component]
fn banners(state: ModifiedState) -> NodeHandle {
    let ModifiedState {
        done, notice, busy, ..
    } = state;
    rsx! {
        div {
            div { class: "banner banner--info",
                div { class: "banner__body",
                    strong { "Reset puts the files\u{2019} version into the draft." }
                    p { "Nothing changes on the site until the draft is published. Your edits stay in history and can be reverted to." }
                }
                button { class: "btn btn--ghost btn--sm", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.reset(None),
                    "Reset all to files"
                }
            }
            if done.with(Option::is_some) {
                div { class: "banner banner--warn", role: "status",
                    div { class: "banner__body",
                        strong { {move || done.with(|d| d.as_ref().map(|d| done_text(&d.paths)).unwrap_or_default())} }
                        p { "Publish the draft to make it live." }
                    }
                    button { class: "btn btn--quiet btn--sm", r#type: "button",
                        disabled: {move || busy.get()},
                        onclick: move || state.undo(),
                        "Undo"
                    }
                    button { class: "btn btn--primary btn--sm", r#type: "button",
                        onclick: move || state.open_draft(),
                        "Open the draft"
                    }
                }
            }
            if !notice.with(String::is_empty) {
                div { class: "errorbox", role: "alert", style: "margin-bottom:1rem",
                    strong { "That didn\u{2019}t work." }
                    p { {move || notice.get()} }
                }
            }
        }
    }
}

/// One differing path: reset in the draft, or its line, actions and diff.
#[component]
fn file_row(state: ModifiedState, row: Row) -> NodeHandle {
    let ModifiedState { done, against, .. } = state;
    let path = row.file.path.clone();
    let reset_here = {
        let path = path.clone();
        move || done.with(|d| d.as_ref().is_some_and(|d| d.paths.contains(&path)))
    };
    rsx! {
        div {
            if reset_here() && against.get() == At::Live {
                {reset_row(__scope, state, row.clone())}
            } else {
                {open_row(__scope, state, row.clone())}
            }
        }
    }
}

/// A path reset in the draft while live still has its version.
#[component]
fn reset_row(state: ModifiedState, row: Row) -> NodeHandle {
    let ModifiedState { busy, .. } = state;
    let since = match row.by.last() {
        Some(n) => format!(" \u{00B7} live still has r{n}\u{2019}s version until you publish"),
        None => " \u{00B7} live keeps its version until you publish".to_owned(),
    };
    rsx! {
        div { class: "fitem fitem--done",
            div { class: "fitem__row",
                span { class: "fileline", {change_letter(__scope, row.file.status.clone())} {row.file.path.clone()} }
                span { class: "fitem__what", span { class: "fitem__done", "Reset in the draft" } {since} }
                div { class: "fitem__acts",
                    button { class: "btn btn--quiet btn--sm", r#type: "button",
                        disabled: {move || busy.get()},
                        onclick: move || state.undo(),
                        "Undo"
                    }
                }
            }
        }
    }
}

/// A path that differs: what happened to it, show/hide, reset, and its diff.
#[component]
fn open_row(state: ModifiedState, row: Row) -> NodeHandle {
    let ModifiedState { open, busy, .. } = state;
    let Row {
        file,
        by,
        draft_only,
    } = row;
    let path = file.path.clone();
    let is_open = {
        let path = path.clone();
        Memo::new(move || open.with(|o| o.contains(&path)))
    };
    let noun = if file.status == "modified" {
        "diff"
    } else {
        "file"
    };
    let what = if draft_only {
        "changed in the draft, not live".to_owned()
    } else {
        what_text(&file.status, &by)
    };
    let reset_title = match file.status.as_str() {
        "added" => "The files don\u{2019}t have it, so resetting removes it from the draft",
        "deleted" => "The files still have it, so resetting puts it back in the draft",
        _ => "Puts the files\u{2019} version into the draft",
    };
    let (toggle_path, reset_path) = (path.clone(), path.clone());
    let patch = file.patch.clone();
    let binary = file.binary.clone();
    let has_delta = patch.is_some() || binary.is_some();
    rsx! {
        div { class: "fitem",
            div { class: "fitem__row",
                span { class: "fileline", {change_letter(__scope, file.status.clone())} {path.clone()} }
                span { class: "fitem__what",
                    if draft_only {
                        span { class: "stamp stamp--draft", "Draft only" }
                        " "
                    }
                    {what}
                    if has_delta {
                        " \u{00B7} "
                        {delta(__scope, patch.clone(), binary.clone())}
                    }
                }
                div { class: "fitem__acts",
                    button { class: "btn btn--quiet btn--sm", r#type: "button",
                        aria-expanded: {move || is_open.get().to_string()},
                        onclick: move || state.toggle(&toggle_path),
                        {move || format!("{} {noun}", if is_open.get() { "Hide" } else { "Show" })}
                    }
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        title: reset_title,
                        disabled: {move || busy.get()},
                        onclick: move || state.reset(Some(reset_path.clone())),
                        {reset_label(&file.status)}
                    }
                }
            }
            if is_open.get() {
                div { class: "fitem__body",
                    div { class: "diff", style: "margin-top:0",
                        {diff_body(__scope, file.patch.clone(), file.binary.clone(), "the files".to_owned(), "live".to_owned())}
                    }
                }
            }
        }
    }
}

/// The empty state: live is exactly its files.
#[component]
fn nothing_differs(state: ModifiedState) -> NodeHandle {
    let ModifiedState { against, ctx, .. } = state;
    let name = ctx.theme_name();
    let which = if against.get() == At::Draft {
        "draft"
    } else {
        "live revision"
    };
    let id = ctx.theme_id();
    rsx! {
        div { class: "empty",
            h3 { "Nothing differs" }
            p { {format!("{name}\u{2019}s {which} is exactly its files. Edits made here, or over MCP, will show up in this list until they\u{2019}re exported to git and deployed.")} }
            button { class: "btn btn--ghost", r#type: "button",
                onclick: move || ctx.go(ThemeRoute::Edit(id.clone())),
                "Edit the theme"
            }
        }
    }
}

/// A store-owned theme, reached at this screen's address: it has no files, so
/// there is nothing to compare or reset (the server refuses a reset too). The
/// masthead offers no link here; a pasted or old link lands on this.
#[component]
fn no_files(state: ModifiedState) -> NodeHandle {
    let ModifiedState { ctx, .. } = state;
    let name = ctx.theme_name();
    let id = ctx.theme_id();
    rsx! {
        div { class: "empty",
            h3 { "Kept in the site\u{2019}s store" }
            p { {format!("{name} has no theme files, so nothing here differs from them. Its history lists every change, and Export answers the whole theme as a zip.")} }
            button { class: "btn btn--ghost", r#type: "button",
                onclick: move || ctx.go(ThemeRoute::History(id.clone())),
                "See its history"
            }
        }
    }
}
