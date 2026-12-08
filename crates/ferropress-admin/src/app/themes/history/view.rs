//! History's markup: the theme and its live number, the source filters, the
//! timeline (a waiting deploy's marker, then one row per revision), the pager.

use rinch::prelude::*;

use super::super::super::Load;
use super::super::files::count_files;
use super::super::fork::fork_dialog;
use super::super::list_model::kind_phrase;
use super::super::route::ThemeRoute;
use super::super::shared::{change_letter, error_box, theme_masthead};
use super::super::timeline;
use super::HistoryState;
use super::compare::compare_panel;
use super::lineage::lineage_panel;
use super::revert::revert_dialog;
use super::viewer::viewer_panel;
use crate::api;
use crate::api::themes::{At, Rev, preview_page_path};

/// The source filters: label and wire value.
const SOURCES: [(&str, Option<&str>); 7] = [
    ("All", None),
    ("Admin", Some("admin")),
    ("MCP", Some("mcp")),
    ("Deploy", Some("deploy")),
    ("Revert", Some("revert")),
    ("Fork", Some("fork")),
    ("Import", Some("import")),
];

/// A timeline row's classes: reverts stand out, and picked rows show it.
fn row_class(state: HistoryState, n: u64) -> String {
    let revert = state.revisions.with(|r| {
        r.iter()
            .any(|rev| rev.number == n && rev.source == "revert")
    });
    let mut class = "tl__row".to_owned();
    if revert {
        class.push_str(" tl__row--revert");
    }
    if state.picked.with(|p| p.contains(&n)) {
        class.push_str(" tl__row--selected");
    }
    class
}

/// The timeline's marker for a waiting deploy.
fn deploy_marker(conflicts: usize) -> String {
    match conflicts {
        0 => "A deploy is waiting.".to_owned(),
        1 => "A deploy is waiting: 1 conflict.".to_owned(),
        n => format!("A deploy is waiting: {n} conflicts."),
    }
}

/// The history screen.
#[component]
pub(in super::super) fn history_view(state: HistoryState) -> NodeHandle {
    let HistoryState {
        load,
        error,
        done,
        notice,
        ctx,
        ..
    } = state;
    let id = ctx.theme_id();
    rsx! {
        div {
            {theme_masthead(__scope, ctx, "History", vec![
                ThemeRoute::Edit(id.clone()),
                ThemeRoute::Modified(id.clone()),
                ThemeRoute::Export(id),
            ])}
            main { class: "wrap",
                match load.get() {
                    Load::Loading => div { aria-busy: "true",
                        div { class: "hhead",
                            span { class: "plate plate--xl", style: "color:var(--rule-strong)", i { "r" } "\u{00B7}\u{00B7}" }
                            div {
                                span { class: "skel", style: "width:14rem;height:1.6rem" }
                                span { class: "skel", style: "width:24rem;margin-top:.6rem" }
                            }
                        }
                        p { class: "sr-only", role: "status", "Loading history" }
                    },
                    Load::Error => div {
                        {error_box(__scope, "The history didn\u{2019}t load.", error, Callback::new(move || state.reload()))}
                    },
                    Load::Ready => div {
                        {history_head(__scope, state)}
                        if !done.get().is_empty() {
                            div { class: "banner banner--ok", role: "status",
                                div { class: "banner__body", strong { {move || done.get()} } }
                            }
                        }
                        if !notice.get().is_empty() {
                            div { class: "errorbox", role: "alert", style: "margin-bottom:1rem",
                                strong { "That didn\u{2019}t work." }
                                p { {move || notice.get()} }
                            }
                        }
                        {lineage_panel(__scope, state)}
                        {compare_panel(__scope, state)}
                        {viewer_panel(__scope, state)}
                        {filters(__scope, state)}
                        {timeline_list(__scope, state)}
                    },
                }
            }
            {revert_dialog(__scope, state)}
            {fork_dialog(__scope, state.fork)}
        }
    }
}

/// The theme, its live number and the facts beside it.
#[component]
fn history_head(state: HistoryState) -> NodeHandle {
    let HistoryState {
        info,
        revisions,
        lineage,
        ctx,
        ..
    } = state;
    let live = move || info.with(|t| t.live);
    let facts = move || {
        let live = live();
        let since = revisions.with(|r| {
            r.iter()
                .find(|r| r.number == live)
                .map(|r| api::fmt_relative(Some(r.created_at)))
        });
        let head = info.with(|t| t.head);
        let kind = ctx
            .summary
            .with(|s| s.as_ref().map(|s| kind_phrase(&s.kind).to_owned()));
        let mut parts = Vec::new();
        if let Some(since) = since {
            parts.push(format!("since {since}"));
        }
        parts.push(if head == 1 {
            "1 revision".to_owned()
        } else {
            format!("{head} revisions")
        });
        parts.extend(kind);
        // A fork names where it came from: the last ancestor.
        parts.extend(lineage.with(|l| {
            l.as_ref()
                .and_then(|l| l.ancestors.last())
                .map(|a| match a.revision {
                    Some(n) => format!("forked from {} r{n}", a.name),
                    None => format!("forked from {} (built in)", a.name),
                })
        }));
        parts
    };
    let id = ctx.theme_id();
    rsx! {
        div { class: "hhead",
            span { class: "plate plate--xl plate--live", aria-label: {move || format!("Revision {}", live())},
                i { "r" }
                {move || live().to_string()}
            }
            div {
                h1 { class: "hhead__theme", {move || info.with(|t| if t.name.is_empty() { t.id.clone() } else { t.name.clone() })} }
                p { class: "hhead__facts",
                    span { b { "Live" } }
                    for fact in facts() {
                        span { key: fact.clone(), {fact.clone()} }
                    }
                }
            }
            div { class: "hhead__actions",
                button { class: "btn btn--ghost btn--sm", r#type: "button",
                    onclick: move || ctx.go(ThemeRoute::Edit(id.clone())),
                    "Edit"
                }
            }
        }
    }
}

/// The source filter chips.
#[component]
fn filters(state: HistoryState) -> NodeHandle {
    let HistoryState { source, .. } = state;
    let chips: Vec<NodeHandle> = SOURCES
        .into_iter()
        .map(|(label, value)| {
            rsx! {
                button { class: "chipbtn", r#type: "button",
                    aria-pressed: {move || if source.get() == value { "true" } else { "false" }},
                    onclick: move || state.filter(value),
                    {label}
                }
            }
        })
        .collect();
    rsx! {
        div { class: "filters", role: "group", aria-label: "Filter by source",
            span { class: "filters__label", "Source" }
            {chips}
            span { class: "ed__spacer" }
            span { class: "small muted", "Tick two rows to compare them" }
        }
    }
}

/// The timeline: a waiting deploy, then the revisions, then the pager.
#[component]
fn timeline_list(state: HistoryState) -> NodeHandle {
    let HistoryState {
        revisions,
        pending,
        more,
        loading_more,
        source,
        info,
        ctx,
        ..
    } = state;
    rsx! {
        div {
            if revisions.with(Vec::is_empty) {
                div { class: "empty",
                    h3 { "No revisions here" }
                    p { {move || match source.get() {
                        Some(s) => format!("{} has no {} revisions.", ctx.theme_name(), timeline::source_tag(s).0),
                        None => format!("{} has no revisions yet.", ctx.theme_name()),
                    }} }
                    if source.get().is_some() {
                        button { class: "btn btn--ghost", r#type: "button",
                            onclick: move || state.filter(None),
                            "Show all sources"
                        }
                    }
                }
            } else {
                ol { class: "tl", aria-label: "Revisions, newest first",
                    if let Some(waiting) = pending.get() {
                        li { class: "tl__marker",
                            strong { {deploy_marker(waiting.conflicts.len())} }
                            {format!(" Not a revision yet; r{} keeps serving. ", info.with(|t| t.live))}
                            button { class: "linkbtn", r#type: "button",
                                onclick: move || ctx.go(ThemeRoute::Conflicts(ctx.theme_id())),
                                "Resolve conflicts"
                            }
                        }
                    }
                    for (n, rev) in revisions.get().into_iter().map(|rev| (rev.number, rev)) {
                        li { key: format!("{n}:{}", info.with(|t| t.live) == rev.number),
                            class: move || row_class(state, n),
                            {revision_row(__scope, state, rev.clone())}
                        }
                    }
                }
                div { class: "pager",
                    span { {move || {
                        let shown = revisions.with(Vec::len);
                        let head = info.with(|t| t.head);
                        if source.get().is_some() {
                            format!("{shown} shown")
                        } else {
                            format!("Revisions {}\u{2013}{} of {head}", head.saturating_sub(shown as u64) + 1, head)
                        }
                    }} }
                    if more.get() {
                        button { class: "linkbtn", r#type: "button",
                            disabled: {move || loading_more.get()},
                            onclick: move || state.load_more(),
                            {move || if loading_more.get() { "Loading\u{2026}" } else { "Show older revisions" }}
                        }
                    }
                    span { "50 a page" }
                }
            }
        }
    }
}

/// One revision's row: tick, number, source and message, files, who and when,
/// actions.
#[component]
fn revision_row(state: HistoryState, rev: Rev) -> NodeHandle {
    let picked = state.picked;
    let n = rev.number;
    let live = state.live();
    let is_live = n == live;
    let preview = preview_page_path(&state.ctx.theme_id(), Some(n));
    let (src_label, src_class) = timeline::source_tag(&rev.source);
    let note: Option<NodeHandle> =
        timeline::source_note(&rev).map(|note| rsx! { span { " " small { {note} } } });
    let (who, small) = timeline::who(&rev);
    let when = api::fmt_relative(Some(rev.created_at));
    let entries = rev.changes.entries();
    let files: Vec<NodeHandle> = entries
        .iter()
        .map(|(path, status)| {
            let title = format!("View {path} at r{n}");
            let path_text = path.clone();
            let target = path.clone();
            rsx! {
                li { class: "fileline",
                    {change_letter(__scope, (*status).to_owned())}
                    button { class: "linkbtn", r#type: "button",
                        title: title,
                        onclick: move || state.open_viewer(n, Some(target.clone())),
                        {path_text.clone()}
                    }
                }
            }
        })
        .collect();
    let file_count = count_files(entries.len());
    let files: Option<NodeHandle> = (!entries.is_empty()).then(|| {
        rsx! {
            details { class: "tl__files",
                summary { {file_count} }
                ul { {files} }
            }
        }
    });
    let message = if rev.message.is_empty() {
        "(no message)".to_owned()
    } else {
        rev.message.clone()
    };
    let reverting = rev.clone();
    let forking = rev.clone();
    rsx! {
        div { style: "display:contents",
            span { class: "tl__check",
                input { r#type: "checkbox", aria-label: format!("Select r{n}"),
                    checked: {move || picked.with(|p| p.contains(&n))},
                    oninput: move |_: String| state.toggle(n),
                }
            }
            span { class: "tl__num", i { "r" } {n.to_string()} }
            div { class: "tl__main",
                div { class: "tl__line1",
                    if is_live {
                        span { class: "stamp stamp--live", "Live" }
                    }
                    span { class: src_class, {src_label} {note.clone()} }
                }
                p { class: "tl__msg", {message} }
                {files}
            }
            div { class: "tl__who",
                {who}
                if let Some(small) = small.clone() {
                    small { {small} }
                }
                time { class: "tl__when", {when} }
            }
            div { class: "tl__acts",
                button { class: "btn btn--quiet", r#type: "button",
                    onclick: move || state.open_viewer(n, None),
                    "View files"
                }
                a { class: "btn btn--quiet",
                    href: preview,
                    target: "_blank", rel: "noopener",
                    title: "Opens the site with this revision in a new tab",
                    "Preview"
                }
                if !is_live && live > 0 {
                    button { class: "btn btn--quiet", r#type: "button",
                        onclick: move || state.compare(At::Revision(n).into(), At::Live.into()),
                        "Compare with live"
                    }
                    button { class: "btn btn--quiet", r#type: "button",
                        onclick: move || state.open_revert(reverting.clone()),
                        "Revert to this"
                    }
                }
                button { class: "btn btn--quiet", r#type: "button",
                    title: format!("Copy r{n} into a new theme"),
                    onclick: move || state.open_fork(&forking),
                    "Fork"
                }
            }
        }
    }
}
