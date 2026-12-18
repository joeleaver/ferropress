//! What the colour menu does to the document: the colour of the text the selection covers,
//! and the transaction that gives it a colour or takes its colour off. Pure (no view), so
//! it is unit tested here; the menu runs [`recolor`] through `EditorHandle::update`, so a
//! choice is one undoable step.
//!
//! The editor holds a colour as a `text_color` mark whose `color` the bridge reads and
//! writes ([`ferropress_editor_bridge::color`]): a theme colour as `var(--fp-color-NAME)`,
//! so the words show in the theme's swatch, an exact colour as itself.

use ferropress_editor_bridge::color::{editor_run_color, mark_color};
use rinch_editor_core::commands::marks_at;
use rinch_editor_core::{AttrValue, Attrs, EditorState, Mark, Node, Transaction};

/// The editor's mark for a colour.
const MARK: &str = "text_color";

/// The colour of the text the selection covers.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Current {
    /// No text that takes a colour (a code block, or a selection of no words).
    Nothing,
    /// All of it has this one (`None`: the theme's own), as a run stores it.
    One(Option<String>),
    /// It differs.
    Mixed,
}

/// The colour a run stores for `marks`, the marks of some text.
fn color_of(marks: &[Mark]) -> Option<String> {
    marks
        .iter()
        .find(|m| m.type_name() == MARK)
        .and_then(|m| m.attrs.get_str("color"))
        .and_then(editor_run_color)
}

/// Whether text at `pos` is in a code block, where words keep no colour.
fn in_code(doc: &Node, pos: usize) -> bool {
    doc.resolve(rinch_editor_core::Pos(pos))
        .is_ok_and(|r| r.parent().type_name() == "code_block")
}

pub(super) fn current(state: &EditorState) -> Current {
    let sel = &state.selection;
    if sel.is_empty() {
        let pos = sel.from().0;
        if in_code(&state.doc, pos) {
            return Current::Nothing;
        }
        let marks = state
            .stored_marks
            .clone()
            .unwrap_or_else(|| marks_at(state, pos));
        return Current::One(color_of(&marks));
    }
    let mut colors = Vec::new();
    for (from, to) in sel.ranges(&state.doc) {
        state
            .doc
            .nodes_between(from.0, to.0, &mut |node, _pos, parent| {
                if node.is_text() && parent.is_none_or(|p| p.type_name() != "code_block") {
                    colors.push(color_of(node.marks()));
                }
                true
            });
    }
    let mut colors = colors.into_iter();
    let Some(first) = colors.next() else {
        return Current::Nothing;
    };
    if colors.all(|c| c == first) {
        Current::One(first)
    } else {
        Current::Mixed
    }
}

/// Every `text_color` mark in `from..to`, each once.
fn colors_in(doc: &Node, from: usize, to: usize) -> Vec<Mark> {
    let mut found: Vec<Mark> = Vec::new();
    doc.nodes_between(from, to, &mut |node, _pos, _parent| {
        for mark in node.marks() {
            if mark.type_name() == MARK && !found.contains(mark) {
                found.push(mark.clone());
            }
        }
        true
    });
    found
}

/// The transaction that gives the selection's text `color` (a theme colour's name, or an
/// exact colour), or takes its colour off (`None`); for a caret, what is typed next.
/// `None` when that can't be done: `color` is no text colour, or the editor has no
/// colour mark.
pub(super) fn recolor(state: &EditorState, color: Option<&str>) -> Option<Transaction> {
    let mark_type = state.schema().mark_type(MARK)?.clone();
    let mark = match color {
        Some(c) => {
            let value = mark_color(c, true)?;
            Some(Mark::new(
                mark_type,
                Attrs::from_iter([("color", AttrValue::from(value))]),
            ))
        }
        None => None,
    };
    let mut tr = state.tr();
    let sel = &state.selection;
    if sel.is_empty() {
        let base = state
            .stored_marks
            .clone()
            .unwrap_or_else(|| marks_at(state, sel.from().0));
        let mut next: Vec<Mark> = base.into_iter().filter(|m| m.type_name() != MARK).collect();
        if let Some(mark) = mark {
            next = mark.add_to_set(&next);
        }
        tr.set_stored_marks(Some(next));
        return Some(tr);
    }
    // A mark moves nothing, so every range stays valid.
    for (from, to) in sel.ranges(&state.doc) {
        for old in colors_in(&state.doc, from.0, to.0) {
            tr.remove_mark(from.0, to.0, old).ok()?;
        }
        if let Some(mark) = &mark {
            tr.add_mark(from.0, to.0, mark.clone()).ok()?;
        }
    }
    Some(tr)
}

#[cfg(test)]
#[path = "color_edit_tests.rs"]
mod tests;
