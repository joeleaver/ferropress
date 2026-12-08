//! The editor's markup: the bar (what the draft sits on, and its actions), the
//! file tree, the banners, the tabs over the one `CodeEditor`, and the problems.
//! The dialogs are in [`super::dialogs`].

use rinch::prelude::*;
use rinch_code_editor::{CodeEditor, EditorDocument};

use super::super::super::Load;
use super::super::fit;
use super::super::fork::fork_dialog;
use super::super::route::ThemeRoute;
use super::super::shared::{error_box, skeleton_rows, theme_masthead};
use super::super::timeline;
use super::dialogs::editor_dialogs;
use super::model::{self, TreeRow};
use super::upload::asset_panel;
use super::{Dialog, EditorState};
use crate::api::themes::{Issue, ThemeSummary, preview_page_path};

/// `HH:MM` for an epoch-ms time, in the browser's zone.
pub(in super::super) fn clock_at(ms: f64) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
    model::clock(date.get_hours(), date.get_minutes())
}

/// The waiting-deploy banner's headline.
fn deploy_waiting(conflicts: &[String]) -> String {
    if conflicts.is_empty() {
        "A deploy is waiting with new files for this theme.".to_owned()
    } else {
        format!(
            "A deploy is waiting: {} conflict with live edits.",
            conflicts.join(", ")
        )
    }
}

/// The editor screen.
#[component]
pub(in super::super) fn editor_view(state: EditorState) -> NodeHandle {
    let EditorState {
        load, error, ctx, ..
    } = state;
    let id = ctx.theme_id();
    rsx! {
        div {
            {theme_masthead(__scope, ctx, "Edit", vec![
                ThemeRoute::History(id.clone()),
                ThemeRoute::Modified(id.clone()),
                ThemeRoute::Export(id),
            ])}
            match load.get() {
                Load::Loading => div { class: "wrap", {skeleton_rows(__scope, "trow", "Loading the theme\u{2019}s files")} },
                Load::Error => div { class: "wrap",
                    {error_box(__scope, "The theme didn\u{2019}t open.", error, Callback::new(move || state.open(state.id())))}
                },
                Load::Ready => div { class: "ed", style: {move || fit::fill_below("height", state.top.get())},
                    {editor_bar(__scope, state)}
                    {file_tree(__scope, state)}
                    section { class: "ed__main", aria-label: "Editor",
                        {editor_banners(__scope, state)}
                        {editor_tabs(__scope, state)}
                        {code_area(__scope, state)}
                        {problems(__scope, state)}
                    }
                },
            }
            {editor_dialogs(__scope, state)}
            {fork_dialog(__scope, state.fork)}
        }
    }
}

/// What the bar says about the draft.
#[derive(Clone, Debug, PartialEq)]
enum Status {
    /// Just published revision N; no draft open.
    Published(u64),
    /// A draft on revision `from`, with `changed` files.
    Draft { from: u64, changed: usize },
    /// No draft: viewing live revision N (`None` before any revision).
    Live(Option<u64>),
    /// A built-in theme: viewing only.
    BuiltIn,
}

fn status_of(summary: &Option<ThemeSummary>, published: Option<u64>, draft_version: u64) -> Status {
    let Some(summary) = summary else {
        return Status::Live(None);
    };
    if summary.kind == "built_in" {
        return Status::BuiltIn;
    }
    match (&summary.draft, published) {
        (Some(d), _) if draft_version > 0 => Status::Draft {
            from: d.from_revision,
            changed: d.changed_paths.len(),
        },
        (_, Some(n)) => Status::Published(n),
        _ => Status::Live(summary.live_revision),
    }
}

/// The bar: the draft's state, then Discard, Validate and Publish; for the built-in
/// theme, which is only viewed, Fork instead.
#[component]
fn editor_bar(state: EditorState) -> NodeHandle {
    let EditorState {
        draft_version,
        published,
        saving,
        saved_at,
        validating,
        problems,
        validated_ok,
        busy,
        ctx,
        ..
    } = state;
    let status = move || status_of(&ctx.summary.get(), published.get(), draft_version.get());
    let blocker = move || {
        let errors = problems.with(|p| p.iter().filter(|i| i.is_error()).count());
        ctx.summary.with(|s| {
            s.as_ref().and_then(|s| {
                model::publish_blocker(
                    s,
                    draft_version.get(),
                    ctx.unsaved.get() || saving.get(),
                    validated_ok.get(),
                    errors,
                )
            })
        })
    };
    let has_draft = move || matches!(status(), Status::Draft { .. });
    // What Preview shows: the draft (`Some(None)`), the revision on screen, or nothing (the
    // built-in theme, or a theme with no stored revision).
    let preview_rev = move || match status() {
        Status::Draft { .. } => Some(None),
        Status::Published(n) | Status::Live(Some(n)) => Some(Some(n)),
        Status::Live(None) | Status::BuiltIn => None,
    };
    rsx! {
        div { class: "ed__bar",
            match status() {
                Status::Published(n) => div { class: "ed__status", role: "status",
                    span { class: "stamp stamp--live", "Live" }
                    span { b { {format!("Published revision {n}.")} } " The site serves it now. No draft open." }
                    button { class: "linkbtn", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::History(ctx.theme_id())),
                        "See it in history"
                    }
                },
                Status::Draft { from, changed } => div { class: "ed__status",
                    span { class: "stamp stamp--draft", "Draft" }
                    span { "Draft on " b { {format!("revision {from}")} } " of " b { {ctx.theme_name()} } }
                    span { {model::changed_text(changed)} }
                    span { {move || if saving.get() {
                        "\u{00B7} saving\u{2026}".to_owned()
                    } else {
                        saved_at.get().map(|ms| format!("\u{00B7} saved {}", clock_at(ms))).unwrap_or_default()
                    }} }
                },
                Status::Live(Some(n)) => div { class: "ed__status",
                    span { class: "stamp stamp--live", "Live" }
                    span { "Viewing " b { {format!("revision {n}")} } " of " b { {ctx.theme_name()} } ". Your first change starts a draft from it." }
                },
                Status::Live(None) => div { class: "ed__status",
                    span { class: "stamp stamp--live", "Live" }
                    span { "Viewing " b { {ctx.theme_name()} } ". Your first change starts a draft." }
                },
                Status::BuiltIn => div { class: "ed__status",
                    span { class: "tag tag--builtin", "Built-in" }
                    span { "Viewing " b { {ctx.theme_name()} } ". It comes with Ferropress, so it can\u{2019}t be edited here: fork it to edit a copy." }
                },
            }
            span { class: "ed__spacer" }
            match preview_rev() {
                Some(rev) => a { class: "btn btn--ghost btn--sm",
                    href: preview_page_path(&ctx.theme_id(), rev),
                    target: "_blank", rel: "noopener",
                    title: "Opens the site with this theme in a new tab, without publishing",
                    "Preview"
                },
                None => "",
            }
            if has_draft() {
                button { class: "btn btn--quiet btn--sm", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.open_dialog(Dialog::Discard),
                    "Discard draft\u{2026}"
                }
            }
            if matches!(status(), Status::BuiltIn) {
                button { class: "btn btn--primary btn--sm", r#type: "button",
                    title: "Copy the built-in theme into a new theme you can edit",
                    onclick: move || state.fork_built_in(),
                    "Fork\u{2026}"
                }
            } else if validating.get() {
                button { class: "btn btn--ghost btn--sm", r#type: "button", disabled: true,
                    span { class: "spinner", aria-hidden: "true" }
                    " Validating"
                }
            } else {
                button { class: "btn btn--ghost btn--sm", r#type: "button",
                    onclick: move || state.validate(),
                    "Validate"
                }
            }
            if has_draft() {
                span { class: "small muted", {move || blocker().unwrap_or_default()} }
                button { class: "btn btn--primary btn--sm", r#type: "button",
                    disabled: {move || blocker().is_some() || busy.get()},
                    onclick: move || state.open_publish(),
                    "Publish\u{2026}"
                }
            }
        }
    }
}

/// The file tree, its New and Delete buttons, and the legend.
#[component]
fn file_tree(state: EditorState) -> NodeHandle {
    let EditorState {
        files,
        selected,
        ctx,
        ..
    } = state;
    let rows = move || {
        let changed = ctx
            .summary
            .with(|s| {
                s.as_ref()
                    .and_then(|s| s.draft.as_ref())
                    .map(|d| d.changed_paths.clone())
            })
            .unwrap_or_default();
        files.with(|f| model::tree_rows(f, &changed))
    };
    let editable = !state.read_only();
    rsx! {
        aside { class: "ed__side", aria-label: "Theme files",
            div { class: "tree__head",
                span { {ctx.theme_id()} }
                if editable {
                    span {
                        button { class: "btn btn--quiet btn--sm", r#type: "button", title: "New text file",
                            onclick: move || {
                                state.action_error.set(String::new());
                                state.open_dialog(Dialog::NewFile);
                            },
                            "+ File"
                        }
                        button { class: "btn btn--quiet btn--sm", r#type: "button",
                            title: "Upload an image or a font",
                            onclick: move || state.open_upload(),
                            "Upload"
                        }
                        button { class: "btn btn--quiet btn--sm", r#type: "button",
                            title: "Delete the file selected in the tree from the draft",
                            disabled: {move || selected.get().is_none()},
                            onclick: move || state.delete_selected(),
                            "Delete"
                        }
                    }
                }
            }
            ul { class: "tree", role: "tree",
                for row in rows() {
                    li { key: row.key.clone(), role: "treeitem",
                        {tree_row(__scope, state, row.clone())}
                    }
                }
            }
            div { class: "legend", aria-label: "Legend",
                span { b { class: "fs fs--m", "M" } " modified against the files" }
                span { b { class: "fs fs--a", "A" } " added \u{00B7} " b { class: "fs fs--d", "D" } " deleted" }
                span { b { class: "fs fs--c", "C" } " conflicts with a waiting deploy" }
                span { i { class: "tree__dot" } " changed in this draft, not live" }
            }
        }
    }
}

/// One line of the tree.
#[component]
fn tree_row(state: EditorState, row: TreeRow) -> NodeHandle {
    if row.is_dir {
        return rsx! { span { class: "tree__item tree__item--dir", {row.label.clone()} } };
    }
    let indent = if row.nested {
        "padding-left:1.65rem"
    } else {
        ""
    };
    let mark: Option<NodeHandle> = row
        .mark
        .map(|(letter, class, title)| rsx! { b { class: class, title: title, {letter} } });
    let dot: Option<NodeHandle> = (row.in_draft && !row.draft_deleted)
        .then(|| rsx! { i { class: "tree__dot", title: "Changed in this draft" } });
    if row.draft_deleted {
        let path = row.path.clone();
        return rsx! {
            div { class: "tree__item tree__item--deleted", style: indent,
                span { {row.label.clone()} }
                i { class: "tree__dot", title: "Deleted in this draft" }
                if !state.read_only() {
                    button { class: "linkbtn small", r#type: "button", style: "margin-left:auto",
                        onclick: move || state.restore(path.clone()),
                        "Restore"
                    }
                }
            }
        };
    }
    let path = row.path.clone();
    let open_path = row.path.clone();
    let selected = state.selected;
    let deleted = if row.mark.is_some_and(|m| m.0 == "D") {
        " tree__item--deleted"
    } else {
        ""
    };
    rsx! {
        button {
            class: {move || {
                let open = selected.with(|s| s.as_deref() == Some(path.as_str()));
                format!("tree__item{deleted}{}", if open { " is-open" } else { "" })
            }},
            r#type: "button",
            style: indent,
            onclick: move || state.open_file(open_path.clone(), None),
            span { {row.label.clone()} }
            {dot}
            {mark}
        }
    }
}

/// The banners over the code: a waiting deploy, a draft behind live, the
/// stale draft, a refused action.
#[component]
fn editor_banners(state: EditorState) -> NodeHandle {
    let EditorState {
        stale,
        action_error,
        dialog,
        busy,
        ctx,
        ..
    } = state;
    let pending = move || {
        ctx.summary.with(|s| {
            s.as_ref()
                .filter(|s| s.deploy_outside_draft())
                .and_then(|s| s.pending_rebase.clone())
        })
    };
    let behind = move || {
        ctx.summary.with(|s| {
            s.as_ref().and_then(|s| {
                let draft = s.draft.as_ref()?;
                let live = s.live_revision?;
                (live != draft.from_revision && state.draft_version.get() > 0)
                    .then_some((draft.from_revision, live))
            })
        })
    };
    rsx! {
        div {
            if let Some(waiting) = pending() {
                div { class: "banner banner--conflict", role: "status", style: "margin:0;border-radius:0;border-width:0 0 1px 4px",
                    div { class: "banner__body",
                        strong { {deploy_waiting(&waiting.conflicts)} }
                        p { "This draft sits on the older files, so it can\u{2019}t publish until the new files are brought in. Your draft\u{2019}s changes are merged onto them; any file both sides changed is listed to resolve." }
                    }
                    button { class: "btn btn--primary btn--sm", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::Conflicts(ctx.theme_id())),
                        "Bring in the new files"
                    }
                }
            }
            if let Some((from, live)) = behind() {
                div { class: "banner banner--warn", role: "status", style: "margin:0;border-radius:0;border-width:0 0 1px 4px",
                    div { class: "banner__body",
                        strong { {format!("Revision {live} went live after this draft started.")} }
                        p { {format!("This draft sits on revision {from}, so it can\u{2019}t publish until it\u{2019}s updated. Updating merges your changed files onto r{live}; any file both changed is listed to resolve.")} }
                    }
                    button { class: "btn btn--primary btn--sm", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::History(ctx.theme_id())),
                        {format!("See r{live}")}
                    }
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        disabled: {move || busy.get()},
                        onclick: move || state.update_draft(),
                        "Update the draft"
                    }
                }
            }
            if stale.get() {
                div { class: "banner banner--warn", role: "alert", style: "margin:0;border-radius:0;border-width:0 0 1px 4px",
                    div { class: "banner__body",
                        strong { "The draft changed while you were typing. Your last change wasn\u{2019}t saved." }
                        p { "Someone else saved the draft first. Reload the draft to get their change; the text you typed stays in its tab so you can copy it back." }
                    }
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        onclick: move || state.reload_draft(),
                        "Reload the draft"
                    }
                }
            }
            if !action_error.get().is_empty() && dialog.get() == Dialog::None {
                div { class: "errorbox", role: "alert", style: "margin:.75rem 1rem",
                    strong { "That didn\u{2019}t work." }
                    p { {move || action_error.get()} }
                }
            }
        }
    }
}

/// One tab per open file, each with its unsaved dot or error mark.
#[component]
fn editor_tabs(state: EditorState) -> NodeHandle {
    let tabs = state.tabs;
    let open = move || tabs.with(|t| t.open.iter().map(|t| t.path.clone()).collect::<Vec<_>>());
    rsx! {
        div { class: "tabs", role: "tablist",
            for path in open() {
                div { key: path.clone(), style: "display:contents",
                    {tab_button(__scope, state, path.clone())}
                }
            }
        }
    }
}

/// One tab.
#[component]
fn tab_button(state: EditorState, path: String) -> NodeHandle {
    let EditorState { tabs, problems, .. } = state;
    let (p1, p2, p3, p4, p5) = (
        path.clone(),
        path.clone(),
        path.clone(),
        path.clone(),
        path.clone(),
    );
    rsx! {
        button {
            class: {move || if tabs.with(|t| t.active.as_deref() == Some(p1.as_str())) { "tab is-active" } else { "tab" }},
            role: "tab",
            r#type: "button",
            aria-selected: {move || if tabs.with(|t| t.active.as_deref() == Some(p2.as_str())) { "true" } else { "false" }},
            onclick: move || state.show_tab(p3.clone(), None),
            {path.clone()}
            if tabs.with(|t| t.get(&p4).is_some_and(|t| t.is_dirty())) {
                i { class: "tree__dot", title: "Not saved yet" }
            }
            if problems.with(|p| model::has_error(p, &p5)) {
                i { class: "tab__err", title: "Has an error" }
            }
            span { class: "tab__x", role: "button", aria-label: "Close",
                onclick: {
                    let path = path.clone();
                    move || state.close_tab(path.clone())
                },
                "\u{00D7}"
            }
        }
    }
}

/// The code area: the one `CodeEditor` while a file is open, else a note.
#[component]
fn code_area(state: EditorState) -> NodeHandle {
    let EditorState {
        tabs,
        asset,
        open_error,
        handle,
        ctx,
        ..
    } = state;
    let read_only = Signal::new(state.read_only());
    // The editor stays mounted while any tab is open; a note for a file that
    // didn't open, or isn't text, covers it rather than replacing it.
    rsx! {
        div { class: "code",
            if tabs.with(|t| t.active.is_some()) {
                div { class: "code__fill",
                    CodeEditor {
                        text: String::new(),
                        language: String::new(),
                        document: state.active_doc().unwrap_or_else(|| EditorDocument::new("", "")),
                        handle: handle.get(),
                        read_only: read_only,
                        theme: ctx.scheme,
                        on_change: Callback::new(move || state.edited()),
                    }
                }
            }
            if let Some((path, message)) = open_error.get() {
                div { class: "code__over",
                    div { class: "errorbox", role: "alert", style: "margin:1.25rem",
                        strong { {format!("{path} didn\u{2019}t open.")} }
                        p { {message.clone()} }
                        button { class: "btn btn--ghost btn--sm", r#type: "button",
                            onclick: move || state.open_file(path.clone(), None),
                            "Try again"
                        }
                    }
                }
            } else if let Some(shown) = asset.get() {
                div { class: "code__over",
                    {asset_panel(__scope, state, shown)}
                }
            } else if tabs.with(|t| t.active.is_none()) {
                p { class: "code__note", "Pick a file in the tree to open it." }
            }
        }
    }
}

/// The problems list: the last validation's (or the last save's quick check),
/// each opening its file at its line.
#[component]
fn problems(state: EditorState) -> NodeHandle {
    let EditorState {
        problems,
        validated_at,
        validating,
        ..
    } = state;
    rsx! {
        div {
            if validating.get() {
                div { class: "problems",
                    div { class: "problems__head", role: "status",
                        span { class: "spinner", aria-hidden: "true" }
                        strong { "Validating the draft" }
                        span { class: "muted", "rendering this site\u{2019}s real pages" }
                    }
                }
            } else if !problems.with(Vec::is_empty) || validated_at.get().is_some() {
                div { class: "problems", aria-label: "Validation results",
                    div { class: "problems__head", role: "status",
                        strong { {move || problems.with(|p| timeline::problems_summary(p))} }
                        span { class: "muted", {move || match validated_at.get() {
                            Some(ms) => format!("Validated {} \u{00B7} Publish runs this again and refuses on errors", clock_at(ms)),
                            None => "Found on save \u{00B7} Validate runs every check".to_owned(),
                        }} }
                    }
                    for (index, issue) in problems.get().into_iter().enumerate() {
                        div { key: format!("{index}:{}:{}", issue.check, issue.message), style: "display:contents",
                            {problem_row(__scope, state, issue.clone())}
                        }
                    }
                }
            }
        }
    }
}

/// One problem; a click opens its file at its line.
#[component]
fn problem_row(state: EditorState, issue: Issue) -> NodeHandle {
    let error = issue.is_error();
    let where_ = timeline::problem_where(&issue);
    let target = issue.path.clone();
    let line = issue.line;
    rsx! {
        button {
            class: if error { "problem" } else { "problem problem--warn" },
            r#type: "button",
            onclick: move || {
                if let Some(path) = target.clone() {
                    state.open_file(path, line);
                }
            },
            i { class: if error { "sev" } else { "sev sev--warn" }, aria-label: if error { "Error" } else { "Warning" } }
            span { class: "problem__where", {where_} }
            span { {issue.message.clone()} }
            span { class: "problem__check", {issue.check.clone()} }
        }
    }
}
