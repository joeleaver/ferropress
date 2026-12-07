//! The conflicts screen's frame: the heading, the progress steps, the panel
//! that brings the new files in, the file lists (in [`super::rows`]), the
//! closing banner, and the empty, loading and error states.

use rinch::prelude::*;

use super::super::super::Load;
use super::super::files::count_files;
use super::super::route::ThemeRoute;
use super::super::shared::{change_letter, error_box, skeleton_rows, theme_masthead};
use super::super::timeline::{self, short_hash};
use super::ConflictsState;
use super::model;
use super::rows::{conflict_row, older_row};

/// The screen.
#[component]
pub(in super::super) fn conflicts_view(state: ConflictsState) -> NodeHandle {
    let ConflictsState {
        load,
        error,
        pending,
        in_draft,
        ctx,
        ..
    } = state;
    let id = ctx.theme_id();
    rsx! {
        div {
            {theme_masthead(__scope, ctx, "Conflicts", vec![
                ThemeRoute::Edit(id.clone()),
                ThemeRoute::History(id.clone()),
                ThemeRoute::Modified(id),
            ])}
            main { class: "wrap",
                match load.get() {
                    Load::Loading => div {
                        {skeleton_rows(__scope, "fitem", "Reading the waiting deploy")}
                    },
                    Load::Error => div {
                        {error_box(__scope, "The waiting deploy didn\u{2019}t load.", error, Callback::new(move || state.reload()))}
                    },
                    Load::Ready => div {
                        if pending.with(Option::is_none) {
                            {nothing_waiting(__scope, state)}
                        } else {
                            div {
                                {heading(__scope, state)}
                                {steps(__scope, state)}
                                {notices(__scope, state)}
                                if in_draft.get() {
                                    {resolving(__scope, state)}
                                } else {
                                    {bring_in_panel(__scope, state)}
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

/// "A deploy is waiting", and what it brings.
#[component]
fn heading(state: ConflictsState) -> NodeHandle {
    let ConflictsState { pending, ctx, .. } = state;
    let sub = Memo::new(move || {
        let live = ctx
            .summary
            .with(|s| s.as_ref().and_then(|s| s.live_revision).unwrap_or(0));
        pending.with(|p| {
            p.as_ref().map(|p| {
                format!(
                    "New files, tree {}, are waiting. {}. Revision {live} keeps serving until you publish.",
                    short_hash(&p.onto),
                    model::conflicts_sentence(p.conflicts.len())
                )
            })
        })
        .unwrap_or_default()
    });
    rsx! {
        div { class: "galley__head",
            div {
                h1 { class: "galley__title", "A deploy is waiting" }
                p { class: "galley__sub", {move || sub.get()} }
            }
        }
    }
}

/// The four steps, the current one marked.
#[component]
fn steps(state: ConflictsState) -> NodeHandle {
    let ConflictsState {
        in_draft,
        conflicts,
        ..
    } = state;
    let now = move || {
        let (open, unchecked) = state.left();
        model::current_step(in_draft.get(), open, unchecked)
    };
    let class = move |i: usize| {
        let now = now();
        if i < now {
            "is-done"
        } else if i == now {
            "is-now"
        } else {
            ""
        }
    };
    let resolve = Memo::new(move || {
        let (open, _) = state.left();
        model::resolve_label(now(), open, conflicts.with(Vec::len))
    });
    rsx! {
        ol { class: "steps", aria-label: "Progress",
            li { class: {move || class(0)}, "Bring into the draft" }
            li { class: {move || class(1)}, {move || resolve.get()} }
            li { class: {move || class(2)}, "Check older versions" }
            li { class: {move || class(3)}, "Validate and publish" }
        }
    }
}

/// A refused action, or a refused rebase with its retry.
#[component]
fn notices(state: ConflictsState) -> NodeHandle {
    let ConflictsState {
        notice,
        rebase_error,
        busy,
        ..
    } = state;
    rsx! {
        div {
            if !rebase_error.with(String::is_empty) {
                div { class: "errorbox", role: "alert", style: "margin-bottom:1rem",
                    strong { "The new files couldn\u{2019}t be brought into the draft." }
                    p { {move || rebase_error.get()} }
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        disabled: {move || busy.get()},
                        onclick: move || state.bring_in(),
                        "Bring into the draft again"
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

/// Step one: what bringing the new files in will do.
#[component]
fn bring_in_panel(state: ConflictsState) -> NodeHandle {
    let ConflictsState {
        pending, busy, ctx, ..
    } = state;
    let p = pending.get().unwrap_or_default();
    let name = ctx.theme_name();
    let draft = ctx.summary.with(|s| {
        s.as_ref()
            .and_then(|s| s.draft.as_ref())
            .map(|d| d.changed_paths.len())
    });
    let has_conflicts = !p.conflicts.is_empty();
    let has_older = !p.older_versions.is_empty();
    let older_label = if p.older_versions.len() == 1 {
        "Older version"
    } else {
        "Older versions"
    };
    let conflicts = p.conflicts.join(", ");
    let older = p.older_versions.join(", ");
    rsx! {
        div { class: "panel",
            h2 { class: "panel__title", "Bring the new files into the draft" }
            p { {format!("The new files are merged with {name}\u{2019}s live edits, file by file. Files only one side changed are taken from that side. You\u{2019}ll then choose for each file both sides changed.")} }
            if let Some(changed) = draft {
                p { class: "small muted",
                    {format!("The open draft ({}) comes along: its own changes are merged onto the result, and any file it also touches joins the list.", count_files(changed))}
                }
            }
            dl { class: "kv", style: "margin-bottom:1rem",
                if has_conflicts {
                    dt { "Conflicts" }
                    dd { {conflicts.clone()} }
                }
                if has_older {
                    dt { {older_label} }
                    dd { {older.clone()} }
                }
            }
            button { class: "btn btn--primary", r#type: "button",
                disabled: {move || busy.get()},
                onclick: move || state.bring_in(),
                {move || if busy.get() { "Bringing in\u{2026}" } else { "Bring into the draft" }}
            }
        }
    }
}

/// The new files are in the draft: the conflicts, the older versions, what
/// merged cleanly, and the closing banner.
#[component]
fn resolving(state: ConflictsState) -> NodeHandle {
    let ConflictsState {
        conflicts,
        older,
        clean,
        ..
    } = state;
    rsx! {
        section {
            if !conflicts.with(Vec::is_empty) {
                div {
                    h2 { class: "panel__title", "Both sides changed these" }
                    div { class: "flist",
                        for c in conflicts.get() {
                            div { key: format!("{}:{:?}", c.path, c.choice),
                                {conflict_row(__scope, state, c.clone())}
                            }
                        }
                    }
                }
            }
            if !older.with(Vec::is_empty) {
                div {
                    h2 { class: "panel__title", style: "margin-top:2rem", "The new files take these back to an older version" }
                    p { class: "small muted", style: "margin-top:-.4rem", "Usually a revert in git, or an older image that booted late. The files can\u{2019}t say which, so check." }
                    div { class: "flist",
                        for o in older.get() {
                            div { key: format!("{}:{:?}", o.path, o.choice),
                                {older_row(__scope, state, o.clone())}
                            }
                        }
                    }
                }
            }
            if !clean.with(Vec::is_empty) {
                details { class: "panel", style: "margin-top:1.5rem;padding:.8rem 1.1rem",
                    summary {
                        b { "Merge cleanly" }
                        span { class: "muted small", {move || format!(" \u{00B7} {} the draft changes from live, nothing to do", count_files(clean.with(Vec::len)))} }
                    }
                    div { style: "margin-top:.6rem;display:grid;gap:.2rem",
                        for f in clean.get() {
                            div { key: f.path.clone(), class: "fileline",
                                {change_letter(__scope, f.status.clone())}
                                {f.path.clone()}
                            }
                        }
                    }
                }
            }
            {closing(__scope, state)}
        }
    }
}

/// What is left, or the validation and the way to publish.
#[component]
fn closing(state: ConflictsState) -> NodeHandle {
    let ConflictsState {
        checked,
        validating,
        ctx,
        ..
    } = state;
    let left = move || {
        let (open, unchecked) = state.left();
        model::remaining_text(open, unchecked)
    };
    let passed = move || {
        checked.with(|c| {
            c.as_ref()
                .is_some_and(|c| !c.problems.iter().any(|p| p.is_error()))
        })
    };
    let next = ctx
        .summary
        .with(|s| s.as_ref().and_then(|s| s.head).unwrap_or(0))
        + 1;
    rsx! {
        div {
            if left().is_some() {
                div { class: "banner", style: "margin-top:1.5rem",
                    div { class: "banner__body",
                        strong { {move || left().unwrap_or_default()} }
                        p { "Publishing waits until each has a choice." }
                    }
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        disabled: {move || validating.get()},
                        onclick: move || state.validate(),
                        {move || if validating.get() { "Validating\u{2026}" } else { "Validate" }}
                    }
                    button { class: "btn btn--primary btn--sm", r#type: "button", disabled: true, "Publish" }
                }
            } else if passed() {
                div { class: "banner banner--ok", style: "margin-top:1.5rem",
                    div { class: "banner__body",
                        strong { {move || checked.with(|c| c.as_ref().map(|c| format!("Every file has a choice. Validated {}: {}.", super::super::editor::clock_at(c.at_ms), timeline::problems_summary(&c.problems)))).unwrap_or_default()} }
                        p { {format!("Publishing makes revision {next} on the new files, and the deploy stops waiting.")} }
                    }
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        disabled: {move || validating.get()},
                        onclick: move || state.validate(),
                        "Validate again"
                    }
                    button { class: "btn btn--primary btn--sm", r#type: "button",
                        onclick: move || state.publish(),
                        "Publish\u{2026}"
                    }
                }
            } else {
                div { class: "banner", style: "margin-top:1.5rem",
                    div { class: "banner__body",
                        strong { {move || checked.with(|c| match c {
                            Some(c) => format!("Every file has a choice, but the draft doesn\u{2019}t validate: {}.", timeline::problems_summary(&c.problems)),
                            None => "Every file has a choice. Validate the draft before publishing.".to_owned(),
                        })} }
                        p { {move || checked.with(|c| c.as_ref().and_then(|c| c.problems.iter().find(|p| p.is_error()).map(|p| format!("{}: {}", timeline::problem_where(p), p.message)))).unwrap_or_else(|| format!("Publishing makes revision {next} on the new files."))} }
                    }
                    if checked.with(Option::is_some) {
                        button { class: "btn btn--ghost btn--sm", r#type: "button",
                            onclick: move || state.edit(),
                            "Fix in the draft"
                        }
                    }
                    button { class: "btn btn--primary btn--sm", r#type: "button",
                        disabled: {move || validating.get()},
                        onclick: move || state.validate(),
                        {move || if validating.get() { "Validating\u{2026}" } else { "Validate" }}
                    }
                }
            }
        }
    }
}

/// No deploy is waiting.
#[component]
fn nothing_waiting(state: ConflictsState) -> NodeHandle {
    let ctx = state.ctx;
    let name = ctx.theme_name();
    let id = ctx.theme_id();
    rsx! {
        div { class: "empty",
            h3 { "No deploy is waiting" }
            p { {format!("{name}\u{2019}s live revision sits on the newest files. When a deploy changes a file that was also edited here, it waits on this page instead of going live.")} }
            button { class: "btn btn--ghost", r#type: "button",
                onclick: move || ctx.go(ThemeRoute::History(id.clone())),
                "See the history"
            }
        }
    }
}
