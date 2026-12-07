//! One row per file to decide: a conflict (its two sides, keep ours or take
//! theirs) and a file the deploy takes back to an older version (take it, or
//! keep live's).

use rinch::prelude::*;

use super::super::diff_view::diff_body;
use super::model::{self, Side};
use super::{Choice, Conflict, ConflictsState, Older, OlderChoice};
use crate::api::themes::Keep;

/// A conflict: decided (with "Change"), or its choice and both sides.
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
    let (done, what) = match c.choice {
        Choice::Ours => (
            "Kept ours",
            " \u{00B7} the live edits stay; the new files\u{2019} change is dropped",
        ),
        Choice::Theirs => (
            "Took theirs",
            " \u{00B7} the new files\u{2019} version replaces the live edits",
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

/// A conflict still to decide (or reopened): the choice and both sides.
#[component]
fn choosing_row(state: ConflictsState, c: Conflict) -> NodeHandle {
    let busy = state.busy;
    let open = c.choice == Choice::Open;
    let can_write = |side: &Side| *side != Side::Binary;
    let (ours_ok, theirs_ok) = (open || can_write(&c.live), open || can_write(&c.theirs));
    let (p1, p2) = (c.path.clone(), c.path.clone());
    let (ours_pressed, theirs_pressed) = (
        (c.choice == Choice::Ours).to_string(),
        (c.choice == Choice::Theirs).to_string(),
    );
    let what = model::sides_text(c.ours_patch.as_deref(), c.theirs_patch.as_deref());
    let rebuilt = c.theirs_patch.is_some() || matches!(c.theirs, Side::Binary);
    rsx! {
        div { class: "fitem",
            div { class: "fitem__row",
                span { class: "fileline", b { class: "fs fs--c", "C" } {c.path.clone()} }
                span { class: "fitem__what", {what} }
                div { class: "fitem__acts",
                    div { class: "choice", role: "group", aria-label: format!("Resolve {}", c.path),
                        button { r#type: "button", aria-pressed: ours_pressed,
                            disabled: {move || busy.get() || !ours_ok},
                            onclick: move || {
                                if open {
                                    state.resolve(p1.clone(), Keep::Ours);
                                } else {
                                    state.change(p1.clone(), Choice::Ours);
                                }
                            },
                            "Keep ours"
                        }
                        button { r#type: "button", aria-pressed: theirs_pressed,
                            disabled: {move || busy.get() || !theirs_ok},
                            onclick: move || {
                                if open {
                                    state.resolve(p2.clone(), Keep::Theirs);
                                } else {
                                    state.change(p2.clone(), Choice::Theirs);
                                }
                            },
                            "Take theirs"
                        }
                        button { r#type: "button", onclick: move || state.edit(), "Edit" }
                    }
                }
            }
            div { class: "fitem__body",
                div { class: "sides",
                    div {
                        h4 { "Ours: live edits" }
                        p { "the files live sits on \u{2192} live" }
                        div { class: "diff",
                            {diff_body(__scope, c.ours_patch.clone(), None, "the files".to_owned(), "live".to_owned())}
                        }
                    }
                    div {
                        h4 { "Theirs: new files" }
                        p { "the files live sits on \u{2192} the new files" }
                        div { class: "diff",
                            if rebuilt {
                                {diff_body(__scope, c.theirs_patch.clone(), None, "the files".to_owned(), "the new files".to_owned())}
                            } else {
                                p { class: "small muted", style: "padding:.6rem", "The old version couldn\u{2019}t be rebuilt from live\u{2019}s, so this side\u{2019}s diff can\u{2019}t be shown." }
                            }
                        }
                    }
                }
                p { class: "small muted", style: "margin:0",
                    "Until a side is chosen the draft holds live\u{2019}s version. "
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
        live,
        older,
        patch,
        choice,
    } = o;
    let (take_pressed, keep_pressed) = (
        (choice == OlderChoice::TakeOlder).to_string(),
        (choice == OlderChoice::KeepLive).to_string(),
    );
    let (p1, p2, p3, p4) = (path.clone(), path.clone(), path.clone(), path.clone());
    let (p5, p6) = (path.clone(), path.clone());
    let take_ok = choice != OlderChoice::KeepLive || older != Side::Binary;
    let keep_ok = live != Side::Binary;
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
                            disabled: {move || busy.get() || !take_ok},
                            onclick: move || state.check_older(p1.clone(), OlderChoice::TakeOlder),
                            "Take the older version"
                        }
                        button { r#type: "button", aria-pressed: keep_pressed,
                            disabled: {move || busy.get() || !keep_ok},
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
