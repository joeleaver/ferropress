//! A conflict's three versions side by side (the mockup's `.tri`): base, ours and
//! theirs, aligned on the base by [`three_way`], long unchanged runs folded, each
//! side's changes in its own ink and the lines both sides changed ruled as the
//! conflict. A non-text file shows each side's size and hash instead.

use rinch::prelude::*;

use super::super::diff_view::{short_sha, size_text};
use super::super::three_way::{self, Change, Line, Piece, Row};
use super::Conflict;
use super::model::Side;

/// The three panes of conflict `c`, with the key under them for text files.
#[component]
pub(super) fn three_panes(c: Conflict) -> NodeHandle {
    // Ours is live's edits, and the draft's own when the draft holds the conflict.
    let (ours_name, ours_note) = if c.ours_is_draft {
        ("Ours: the draft", "the draft when the new files came in")
    } else {
        ("Ours: live edits", "live")
    };
    let note = |side: &Side, says: &str| match side {
        Side::Absent => "doesn\u{2019}t have this file".to_owned(),
        _ => says.to_owned(),
    };
    let head = rsx! {
        div { class: "tri__head",
            div { h4 { "Base" } p { {note(&c.base, "the files both sides started from")} } }
            div { class: "is-ours", h4 { {ours_name} } p { {note(&c.ours, ours_note)} } }
            div { class: "is-theirs", h4 { "Theirs: new files" } p { {note(&c.theirs, "the files the deploy brings")} } }
        }
    };
    let aria = format!("{}: base, ours and theirs", c.path);
    let texts = (
        c.base.text_or_empty(),
        c.ours.text_or_empty(),
        c.theirs.text_or_empty(),
    );
    let (Some(base), Some(ours), Some(theirs)) = texts else {
        return rsx! {
            div { class: "tri", role: "group", aria-label: aria,
                {head}
                div { class: "tri__binary",
                    div { {side_facts(&c.base)} }
                    div { {side_facts(&c.ours)} }
                    div { {side_facts(&c.theirs)} }
                }
            }
        };
    };
    let pieces: Vec<NodeHandle> = three_way::fold(three_way::align(base, ours, theirs))
        .into_iter()
        .map(|piece| match piece {
            Piece::Row(row) => row_node(__scope, row),
            Piece::Fold(rows) => fold_node(__scope, rows),
        })
        .collect();
    rsx! {
        div {
            div { class: "tri", role: "group", aria-label: aria,
                div { class: "tri__inner",
                    {head}
                    div { class: "tri__body", {pieces} }
                }
            }
            p { class: "trikey",
                span { i { class: "k-ours" } "ours changed it" }
                span { i { class: "k-theirs" } "the new files changed it" }
                span { i { class: "k-both" } "both changed it differently: the conflict" }
                span { i { class: "k-gap" } "no line on that side" }
            }
        }
    }
}

/// A side of a non-text conflict: "6.8 KB · sha256:e1f0a7…5c3e", or that it has no
/// file.
fn side_facts(side: &Side) -> String {
    match side {
        Side::Absent => "No file".to_owned(),
        Side::Text(text) => format!("{} \u{00B7} text", size_text(text.len() as u64)),
        Side::Binary { size, sha256, .. } => match short_sha(sha256) {
            Some(sha) => format!("{} \u{00B7} {sha}", size_text(*size)),
            None => size_text(*size),
        },
    }
}

/// Side `index`'s cell class in a row of `change` (`None`: a stable row).
fn cell_class(cell: &Option<Line>, index: usize, change: Option<Change>) -> &'static str {
    match (cell, change) {
        (None, _) => "is-gap",
        (Some(_), Some(c)) if index == 1 && c.ours() => "is-ours",
        (Some(_), Some(c)) if index == 2 && c.theirs() => "is-theirs",
        _ => "",
    }
}

/// One aligned row.
#[component]
fn row_node(row: Row) -> NodeHandle {
    let Row { cells, change } = row;
    let class = if change == Some(Change::Conflict) {
        "t3 t3--conflict"
    } else {
        "t3"
    };
    let [c0, c1, c2] = [0, 1, 2].map(|i| cell_class(&cells[i], i, change));
    let [(n0, t0), (n1, t1), (n2, t2)] = cells.map(|cell| match cell {
        Some(line) => (line.num.to_string(), line.text),
        None => (String::new(), String::new()),
    });
    rsx! {
        div { class: class,
            b { class: c0, {n0} }
            span { class: c0, {t0} }
            b { class: c1, {n1} }
            span { class: c1, {t1} }
            b { class: c2, {n2} }
            span { class: c2, {t2} }
        }
    }
}

/// Unchanged rows folded away, with a button that shows them.
#[component]
fn fold_node(rows: Vec<Row>) -> NodeHandle {
    let shown = Signal::new(false);
    let label = format!("{} unchanged lines", rows.len());
    rsx! {
        div {
            if shown.get() {
                {rows_node(__scope, rows.clone())}
            } else {
                div { class: "t3fold",
                    {label.clone()}
                    button { r#type: "button", onclick: move || shown.set(true), "Show" }
                }
            }
        }
    }
}

/// Rows, as one block.
#[component]
fn rows_node(rows: Vec<Row>) -> NodeHandle {
    let nodes: Vec<NodeHandle> = rows.into_iter().map(|r| row_node(__scope, r)).collect();
    rsx! { div { {nodes} } }
}
