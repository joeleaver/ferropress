//! The proposed merge under a text conflict's three panes (mockup
//! `conflicts-merge.html`): the server's line merge of ours and theirs, set by
//! [`merge_view`]. A clean one can be used as it is; one with conflict markers
//! opens to edit, and saving waits until no marker is left. Either way the draft
//! then holds the file, which resolves it as edited.

use rinch::prelude::*;

use super::super::super::dom;
use super::super::three_way::Piece;
use super::merge_view::{self, Kind, MergeLine};
use super::{Conflict, ConflictsState};
use crate::api::themes::MergedProposal;

/// The edit field's id, for putting the caret on a marker.
const EDIT_ID: &str = "te-merge-edit";

/// Conflict `c`'s proposed merge (nothing when it has none): read, or open to edit.
#[component]
pub(super) fn merge_sheet(state: ConflictsState, c: Conflict) -> NodeHandle {
    let Some(merged) = c.merged.clone() else {
        return rsx! {};
    };
    let merging = state.merging;
    let path = c.path.clone();
    // A memo, so typing in the merge doesn't build the sheet again.
    let here = Memo::new(move || merging.with(|m| m.as_ref().is_some_and(|(p, _)| *p == path)));
    rsx! {
        div {
            if here.get() {
                {editing(__scope, state, c.path.clone())}
            } else {
                {reading(__scope, state, c.clone(), merged.clone())}
            }
        }
    }
}

/// The merge as the server proposes it, each line set by how it came about.
#[component]
fn reading(state: ConflictsState, c: Conflict, merged: MergedProposal) -> NodeHandle {
    let busy = state.busy;
    let clean = merged.conflicts == 0;
    let ours = c.ours.text_or_empty().unwrap_or("").to_owned();
    let pieces: Vec<NodeHandle> = merge_view::pieces(&merged.content, &ours)
        .into_iter()
        .map(|piece| match piece {
            Piece::Row(line) => line_node(__scope, line),
            Piece::Fold(lines) => fold_node(__scope, lines),
        })
        .collect();
    let (sheet, about) = if clean {
        (
            "merge",
            "Ours, with the new files\u{2019} changes brought in. They changed different lines, so nothing clashes.",
        )
    } else {
        (
            "merge merge--marked",
            "Both sides\u{2019} changes, line by line. Where both changed the same lines, it shows both, between markers.",
        )
    };
    let (p1, p2) = (c.path.clone(), c.path.clone());
    // A merge written earlier opens where it was left.
    let edit_label = if c.edited.is_some() {
        "Edit your merge"
    } else {
        "Edit the merge"
    };
    let foot = if clean {
        rsx! {
            div { class: "merge__foot",
                p { class: "merge__left merge__left--clean",
                    strong { "Merged cleanly." } " Lines in blue come from the new files."
                }
                button { class: "btn btn--quiet btn--sm", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.edit_merge(p1.clone()),
                    {edit_label}
                }
                button { class: "btn btn--primary btn--sm", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.use_merge(p2.clone()),
                    "Use the merged version"
                }
            }
        }
    } else {
        rsx! {
            div { class: "merge__foot",
                p { class: "merge__left",
                    strong { {merge_view::conflicts_left_text(merged.conflicts)} }
                    " Keep the lines you want from each side and delete the markers."
                }
                button { class: "btn btn--ghost btn--sm", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.edit_merge(p1.clone()),
                    {edit_label}
                }
            }
        }
    };
    rsx! {
        div { class: sheet, role: "group", aria-label: format!("Proposed merge of {}", c.path),
            div { class: "merge__head",
                h4 { "Proposed merge" }
                p { {about} }
            }
            div { class: "merge__body", {pieces} }
            {foot}
        }
    }
}

/// The merge open as text to change, with the markers it still holds.
#[component]
fn editing(state: ConflictsState, path: String) -> NodeHandle {
    let ConflictsState { merging, busy, .. } = state;
    let markers = Memo::new(move || state.merge_markers());
    let (group_label, field_label) = (
        format!("Edit the merge of {path}"),
        format!("The merged {path}"),
    );
    rsx! {
        div { class: "merge merge--marked", role: "group", aria-label: group_label,
            div { class: "merge__head",
                h4 { "Editing the merge" }
                p { "Saving writes it to the draft, which resolves the file." }
            }
            textarea { class: "merge__edit", id: EDIT_ID, spellcheck: "false",
                aria-label: field_label,
                value: {move || merging.with(|m| m.as_ref().map(|(_, t)| t.clone()).unwrap_or_default())},
                oninput: move |value: String| merging.update(|m| {
                    if let Some((_, t)) = m.as_mut() {
                        *t = value;
                    }
                }),
            }
            div { class: "merge__foot", style: "border-top:0",
                {markers_note(__scope, merging, markers)}
                button { class: "btn btn--quiet btn--sm", r#type: "button",
                    onclick: move || state.cancel_merge(),
                    "Cancel"
                }
                button { class: "btn btn--primary btn--sm", r#type: "button",
                    disabled: {move || busy.get() || !markers.get().is_empty()},
                    title: {move || if markers.get().is_empty() { "" } else { "Delete the marker lines first" }},
                    onclick: move || state.save_merge(),
                    "Save the merge"
                }
            }
        }
    }
}

/// "2 marker lines left: line 5, line 7", each a button that puts the caret on
/// that line; or that none are left.
#[component]
fn markers_note(
    merging: Signal<Option<(String, String)>>,
    markers: Memo<Vec<usize>>,
) -> NodeHandle {
    rsx! {
        p { class: "merge__left",
            if markers.get().is_empty() {
                span { class: "merge__left--clean", strong { "No markers left." } " Save the merge to resolve the file." }
            } else {
                span {
                    strong { {|| marker_count(markers.get().len())} }
                    span { class: "merge__marks",
                        for num in markers.get() {
                            button { key: num, r#type: "button",
                                onclick: move || {
                                    let at = merging.with(|m| {
                                        m.as_ref().map_or(0, |(_, t)| merge_view::line_start(t, num))
                                    });
                                    dom::caret_at(EDIT_ID, at);
                                },
                                {format!("line {num}")}
                            }
                        }
                    }
                }
            }
        }
    }
}

/// "1 marker line left:", "3 marker lines left:".
fn marker_count(n: usize) -> String {
    if n == 1 {
        "1 marker line left:".to_owned()
    } else {
        format!("{n} marker lines left:")
    }
}

/// One line of the merge.
#[component]
fn line_node(line: MergeLine) -> NodeHandle {
    let class = match line.kind {
        Kind::Plain => "m1",
        Kind::Brought => "m1 m1--theirs",
        Kind::Ours => "m1 m1--ours m1--in",
        Kind::Theirs => "m1 m1--theirs m1--in",
        Kind::Marker => "m1 m1--marker",
    };
    rsx! {
        div { class: class,
            b { {line.num.to_string()} }
            span { {line.text.clone()} }
        }
    }
}

/// Lines as ours has them, folded away, with a button that shows them.
#[component]
fn fold_node(lines: Vec<MergeLine>) -> NodeHandle {
    let shown = Signal::new(false);
    let label = format!("{} lines as ours has them", lines.len());
    rsx! {
        div {
            if shown.get() {
                {lines_node(__scope, lines.clone())}
            } else {
                div { class: "t3fold",
                    {label.clone()}
                    button { r#type: "button", onclick: move || shown.set(true), "Show" }
                }
            }
        }
    }
}

/// Lines, as one block.
#[component]
fn lines_node(lines: Vec<MergeLine>) -> NodeHandle {
    let nodes: Vec<NodeHandle> = lines.into_iter().map(|l| line_node(__scope, l)).collect();
    rsx! { div { {nodes} } }
}
