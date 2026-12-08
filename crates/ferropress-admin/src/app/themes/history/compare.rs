//! The compare panel: two states of the theme (two ticked revisions, or one
//! against live), each file that differs with its `+N −M`, and its diff,
//! unified or side by side. Its bar (what is compared, the layout, Swap and
//! Clear) sits in the page's sticky header, directly under the page bar, so it
//! stays on screen while the diffs and the timeline scroll under it.

use rinch::prelude::*;

use super::super::diff_view::{diff_body, side_by_side_body};
use super::super::files::count_files;
use super::super::shared::{change_letter, delta};
use super::{Comparison, HistoryState};
use crate::api::themes::{At, FileDiff, Side};

/// How a compared side reads: "r32", "live", and another theme's "night r4",
/// "night live".
pub(super) fn side_name(side: &Side) -> String {
    let state = match side.at {
        At::Revision(n) => format!("r{n}"),
        At::Live => "live".to_owned(),
        At::Draft => "the draft".to_owned(),
        At::Base => "the files".to_owned(),
    };
    match &side.theme {
        Some(theme) => format!("{theme} {state}"),
        None => state,
    }
}

/// The compare bar, while a comparison is open or loading (in the header).
#[component]
pub(super) fn compare_bar(state: HistoryState) -> NodeHandle {
    let HistoryState {
        comparison,
        comparing,
        ..
    } = state;
    rsx! {
        div { class: "comparebar__slot",
            if comparing.get() {
                div { class: "comparebar", role: "status",
                    span { class: "spinner", aria-hidden: "true" }
                    span { "Comparing\u{2026}" }
                }
            }
            if let Some(c) = comparison.get() {
                {comparison_bar(__scope, state, c.clone())}
            }
        }
    }
}

/// The bar of one comparison: the two sides, the layout, Swap and Clear.
#[component]
fn comparison_bar(state: HistoryState, c: Comparison) -> NodeHandle {
    let Comparison { from, to, files } = c;
    let side_by_side = state.side_by_side;
    let (from_name, to_name) = (side_name(&from), side_name(&to));
    let count = count_files(files.len());
    rsx! {
        div { class: "comparebar", role: "region", aria-label: "Compare",
            span { class: "comparebar__what", {format!("Comparing {from_name} \u{2192} {to_name} \u{00B7} {count}")} }
            div { class: "choice diffmode", role: "group", aria-label: "Diff layout",
                button { r#type: "button",
                    aria-pressed: {move || (!side_by_side.get()).to_string()},
                    onclick: move || side_by_side.set(false),
                    "Unified"
                }
                button { r#type: "button",
                    aria-pressed: {move || side_by_side.get().to_string()},
                    onclick: move || side_by_side.set(true),
                    "Side by side"
                }
            }
            span { class: "comparebar__spacer" }
            button { class: "btn btn--ghost btn--sm", r#type: "button",
                onclick: move || state.compare(to.clone(), from.clone()),
                "Swap"
            }
            button { class: "btn btn--quiet btn--sm", r#type: "button",
                onclick: move || state.clear_compare(),
                "Clear"
            }
        }
    }
}

/// The compared files, while a comparison is open (under the header).
#[component]
pub(super) fn compare_panel(state: HistoryState) -> NodeHandle {
    let comparison = state.comparison;
    rsx! {
        div {
            if let Some(c) = comparison.get() {
                {comparison_files(__scope, state, c.clone())}
            }
        }
    }
}

/// One comparison's files, each with its diff.
#[component]
fn comparison_files(state: HistoryState, c: Comparison) -> NodeHandle {
    let Comparison { from, to, files } = c;
    let side_by_side = state.side_by_side;
    let (from_name, to_name) = (side_name(&from), side_name(&to));
    let rows: Vec<NodeHandle> = files
        .into_iter()
        .enumerate()
        .map(|(index, file)| {
            compared_file(
                __scope,
                file,
                index == 0,
                side_by_side,
                from_name.clone(),
                to_name.clone(),
            )
        })
        .collect();
    let empty = rows.is_empty();
    rsx! {
        div { class: "panel cmpfiles",
            if empty {
                p { class: "muted", style: "margin:0", "The two are the same: no file differs." }
            }
            {rows}
        }
    }
}

/// One differing file: its line, then its diff (the first one open), laid out
/// as `side_by_side` says.
#[component]
fn compared_file(
    file: FileDiff,
    open: bool,
    side_by_side: Signal<bool>,
    from: String,
    to: String,
) -> NodeHandle {
    let FileDiff {
        path,
        status,
        patch,
        binary,
    } = file;
    let line_patch = patch.clone();
    let binary_sizes_of = binary.clone();
    let body = rsx! {
        div { class: "diff",
            if side_by_side.get() {
                {side_by_side_body(__scope, patch.clone(), binary.clone(), from.clone(), to.clone())}
            } else {
                {diff_body(__scope, patch.clone(), binary.clone(), from.clone(), to.clone())}
            }
        }
    };
    if open {
        rsx! {
            details { open: true,
                summary { class: "fileline",
                    {change_letter(__scope, status)}
                    {path}
                    {delta(__scope, line_patch, binary_sizes_of.clone())}
                }
                {body}
            }
        }
    } else {
        rsx! {
            details {
                summary { class: "fileline",
                    {change_letter(__scope, status)}
                    {path}
                    {delta(__scope, line_patch, binary_sizes_of.clone())}
                }
                {body}
            }
        }
    }
}
