//! One row per file to decide: a conflict (its three versions and its proposed
//! merge; keep ours, take theirs, or use the merge) and a file the deploy takes
//! back to an older version (take it, or keep live's).

use rinch::prelude::*;

use super::super::diff_view::diff_body;
use super::merged::merge_sheet;
use super::model;
use super::panes::three_panes;
use super::{Choice, Conflict, ConflictsState, Older, OlderChoice};
use crate::api::themes::Keep;

/// A conflict: decided (with "Change"), or its choice and its three versions.
#[component]
pub(super) fn conflict_row(state: ConflictsState, c: Conflict) -> NodeHandle {
    let reopened = state.reopened;
    let path = c.path.clone();
    let decided = c.choice != Choice::Open;
    rsx! {
        div {
            if decided && !reopened.with(|r| r.contains(&path)) {
                {decided_row(__scope, state, c.clone())}
            } else {
                {choosing_row(__scope, state, c.clone())}
            }
        }
    }
}

/// A conflict that has its side.
#[component]
fn decided_row(state: ConflictsState, c: Conflict) -> NodeHandle {
    let (done, what) = match (c.choice, c.ours_is_draft) {
        (Choice::Ours, true) => (
            "Kept ours",
            " \u{00B7} the draft\u{2019}s own version stays; the new files\u{2019} change is dropped",
        ),
        (Choice::Ours, false) => (
            "Kept ours",
            " \u{00B7} the live edits stay; the new files\u{2019} change is dropped",
        ),
        (Choice::Theirs, _) => (
            "Took theirs",
            " \u{00B7} the new files\u{2019} version replaces ours",
        ),
        (Choice::Edited, _) => (
            "Edited",
            " \u{00B7} the draft holds a version written here: a merge of both sides, or an edit",
        ),
        _ => (
            "Resolved",
            " \u{00B7} the draft has this file\u{2019}s choice",
        ),
    };
    let path = c.path.clone();
    rsx! {
        div { class: "fitem fitem--done",
            div { class: "fitem__row",
                span { class: "fileline", b { class: "fs fs--c", "C" } {c.path.clone()} }
                span { class: "fitem__what", span { class: "fitem__done", {done} } {what} }
                div { class: "fitem__acts",
                    button { class: "btn btn--quiet btn--sm", r#type: "button",
                        onclick: move || state.reopened.update(|r| r.push(path.clone())),
                        "Change"
                    }
                }
            }
        }
    }
}

/// A conflict still to decide (or reopened): the choice and its three versions.
#[component]
fn choosing_row(state: ConflictsState, c: Conflict) -> NodeHandle {
    let busy = state.busy;
    let (p1, p2) = (c.path.clone(), c.path.clone());
    let (ours_pressed, theirs_pressed) = (
        (c.choice == Choice::Ours).to_string(),
        (c.choice == Choice::Theirs).to_string(),
    );
    let ours_name = if c.ours_is_draft { "The draft" } else { "Live" };
    let what = model::sides_text(ours_name, &c.base, &c.ours, &c.theirs);
    let holds = if c.ours_is_draft {
        "its own"
    } else {
        "live\u{2019}s"
    };
    let panes = three_panes(__scope, c.clone());
    // Only a conflict the draft holds: a merge written for one it doesn't would be
    // weighed again by the next rebase.
    let merge = c.kept.then(|| merge_sheet(__scope, state, c.clone()));
    rsx! {
        div { class: "fitem",
            div { class: "fitem__row",
                span { class: "fileline", b { class: "fs fs--c", "C" } {c.path.clone()} }
                span { class: "fitem__what", {what} }
                div { class: "fitem__acts",
                    div { class: "choice", role: "group", aria-label: format!("Resolve {}", c.path),
                        button { r#type: "button", aria-pressed: ours_pressed,
                            disabled: {move || busy.get()},
                            onclick: move || state.resolve(p1.clone(), Keep::Ours),
                            "Keep ours"
                        }
                        button { r#type: "button", aria-pressed: theirs_pressed,
                            disabled: {move || busy.get()},
                            onclick: move || state.resolve(p2.clone(), Keep::Theirs),
                            "Take theirs"
                        }
                        button { r#type: "button", onclick: move || state.edit(), "Edit" }
                    }
                }
            }
            div { class: "fitem__body",
                {panes}
                {merge}
                p { class: "small muted", style: "margin:0",
                    {format!("Until a side is chosen the draft keeps {holds} version. ")}
                    b { "Edit" }
                    " opens the draft, so you can combine both sides by hand: writing the file resolves it."
                }
            }
        }
    }
}

/// A file the deploy takes back to an older version.
#[component]
pub(super) fn older_row(state: ConflictsState, o: Older) -> NodeHandle {
    let ConflictsState { busy, open, .. } = state;
    let Older {
        path,
        patch,
        choice,
        ..
    } = o;
    let (take_pressed, keep_pressed) = (
        (choice == OlderChoice::TakeOlder).to_string(),
        (choice == OlderChoice::KeepLive).to_string(),
    );
    let (p1, p2, p3, p4) = (path.clone(), path.clone(), path.clone(), path.clone());
    let (p5, p6) = (path.clone(), path.clone());
    let what = match choice {
        OlderChoice::KeepLive => "Live\u{2019}s version stays in the draft.",
        _ => "Back to the version an earlier deploy had (the files live sits on changed it).",
    };
    let has_diff = patch.is_some();
    rsx! {
        div { class: "fitem",
            div { class: "fitem__row",
                span { class: "fileline", b { class: "fs fs--o", "O" } {path.clone()} }
                span { class: "fitem__what", {what} }
                div { class: "fitem__acts",
                    div { class: "choice", role: "group", aria-label: format!("Check {path}"),
                        button { r#type: "button", aria-pressed: take_pressed,
                            disabled: {move || busy.get()},
                            onclick: move || state.check_older(p1.clone(), OlderChoice::TakeOlder),
                            "Take the older version"
                        }
                        button { r#type: "button", aria-pressed: keep_pressed,
                            disabled: {move || busy.get()},
                            onclick: move || state.check_older(p2.clone(), OlderChoice::KeepLive),
                            "Keep live"
                        }
                    }
                    if has_diff {
                        button { class: "btn btn--quiet btn--sm", r#type: "button",
                            aria-expanded: {move || open.with(|o| o.contains(&p3)).to_string()},
                            onclick: move || state.toggle(&p4),
                            {move || if open.with(|o| o.contains(&p5)) { "Hide diff" } else { "Show diff" }}
                        }
                    }
                }
            }
            if has_diff && open.with(|o| o.contains(&p6)) {
                div { class: "fitem__body",
                    div { class: "diff", style: "margin-top:0",
                        {diff_body(__scope, patch.clone(), None, "live".to_owned(), "the older version".to_owned())}
                    }
                }
            }
        }
    }
}
