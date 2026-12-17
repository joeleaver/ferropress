//! The toolbar's Size menu: the font sizes the active theme declares, by label, and
//! "Default size" for the theme's own. It sets the size of the paragraphs and headings in
//! the selection as one undoable step ([`text_attr`](super::text_attr)). The text keeps
//! its size on screen: how large a size is belongs to the theme's CSS, which the preview
//! shows.
//!
//! A size the theme doesn't declare (from a theme since switched away from) stays on the
//! block, and the menu shows it as "<name> (not in this theme)", marked. The menu is left
//! out when there is nothing to choose or see: the theme declares no sizes and the text at
//! the caret has none.

use ferropress_editor_bridge::FONT_SIZE_ATTR;
use rinch::prelude::*;
use rinch_editor_core::{EditorState, Node, Selection, Transaction};
use rinch_web::EditorHandle;
use wasm_bindgen_futures::spawn_local;

use super::super::AuthCtx;
use super::text_attr::{set, targets};
use crate::api::{self, FontSizeOption};

/// The active theme's font sizes, loaded when an editor view opens.
pub(in crate::app) type FontSizes = Signal<Vec<FontSizeOption>>;

/// Fetch the active theme's font sizes into a new [`FontSizes`], each time an editor view
/// opens, as the theme can be switched or edited in between. A 401 routes to login; any
/// other failure leaves the list empty (the menu then shows only what the text has).
pub(in crate::app) fn load(auth: AuthCtx) -> FontSizes {
    let sizes = Signal::new(Vec::new());
    spawn_local(async move {
        match api::list_font_sizes().await {
            Ok(list) => sizes.set(list),
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
    sizes
}

/// The size of the text the selection covers.
#[derive(Clone, Debug, PartialEq)]
enum Current {
    /// Nothing that takes a size (the caret in a quote or a code block).
    Nothing,
    /// Every paragraph and heading has this one (`None`: the theme's own).
    One(Option<String>),
    /// They differ.
    Mixed,
}

fn current(doc: &Node, selection: &Selection) -> Current {
    let mut sizes = targets(doc, selection, FONT_SIZE_ATTR)
        .into_iter()
        .map(|(_, size)| size);
    let Some(first) = sizes.next() else {
        return Current::Nothing;
    };
    if sizes.all(|s| s == first) {
        Current::One(first)
    } else {
        Current::Mixed
    }
}

/// The transaction that gives every paragraph and heading in the selection `size` (`None`
/// for the theme's own). `None` when that changes nothing.
fn resize(state: &EditorState, size: Option<&str>) -> Option<Transaction> {
    let targets = targets(&state.doc, &state.selection, FONT_SIZE_ATTR);
    set(state, targets, FONT_SIZE_ATTR, size)
}

/// One entry of the menu: the name stored (`""` for the theme's own) and what it reads.
#[derive(Clone, Debug, Default, PartialEq)]
struct Choice {
    value: String,
    label: String,
}

/// The menu's entries over text of size `now`: the theme's own size, the sizes it
/// declares, and the text's own when the theme lacks it. Empty when there is nothing to
/// choose or see (the menu is then left out).
fn choices(sizes: &[FontSizeOption], now: &Current) -> Vec<Choice> {
    if sizes.is_empty() && matches!(now, Current::Nothing | Current::One(None)) {
        return Vec::new();
    }
    let mut out = vec![Choice {
        value: String::new(),
        label: "Default size".to_owned(),
    }];
    out.extend(sizes.iter().map(|s| Choice {
        value: s.name.clone(),
        label: if s.label.is_empty() {
            s.name.clone()
        } else {
            s.label.clone()
        },
    }));
    if let Some(name) = missing(sizes, now) {
        out.push(Choice {
            value: name.to_owned(),
            label: format!("{name} (not in this theme)"),
        });
    }
    out
}

/// The text's size, when the theme doesn't declare it.
fn missing<'a>(sizes: &[FontSizeOption], now: &'a Current) -> Option<&'a str> {
    match now {
        Current::One(Some(name)) if !sizes.iter().any(|s| s.name == *name) => Some(name),
        _ => None,
    }
}

/// The Size menu for the editor in `editor`; `tick` is its change tick.
#[component]
pub(super) fn size_menu(
    editor: Signal<EditorHandle>,
    tick: Signal<u64>,
    sizes: FontSizes,
) -> NodeHandle {
    let now = Memo::new(move || {
        tick.get();
        let handle = editor.get();
        current(&handle.doc(), &handle.selection())
    });
    let list = Memo::new(move || choices(&sizes.get(), &now.get()));
    let lacking = Memo::new(move || missing(&sizes.get(), &now.get()).is_some());
    // Which entry is the text's, by its place, so the mark holds whichever arrives last:
    // the list (loaded) or the caret.
    let at = Memo::new(move || match now.get() {
        Current::Nothing => Some(0),
        Current::Mixed => None,
        Current::One(size) => {
            let size = size.unwrap_or_default();
            list.get().iter().position(|c| c.value == size)
        }
    });
    let entry = move |i: usize| list.get().get(i).cloned().unwrap_or_default();
    rsx! {
        select {
            class: "blocktype blocktype--size",
            aria-label: "Text size",
            style: {move || if list.get().is_empty() { "display:none" } else { "" }},
            disabled: {move || now.get() == Current::Nothing},
            data-missing: {move || if lacking.get() { "true" } else { "false" }},
            title: {move || if lacking.get() {
                "This theme has no such size; the text shows at its usual size until a theme that has it is active"
            } else { "Text size" }},
            onchange: move |v: String| {
                let handle = editor.get();
                handle.update(|state| resize(state, (!v.is_empty()).then_some(v.as_str())));
                tick.update(|t| *t += 1);
                handle.focus();
            },
            // Shown, never offered: the selection covers text of several sizes.
            option {
                value: "", disabled: true, hidden: true,
                selected: {move || at.get().is_none()},
                "Mixed sizes"
            }
            // Each by its place, its value and label read from the list, so a list that
            // changes (loaded, or the caret moved) redraws only what differs.
            for i in 0..list.get().len() {
                option {
                    key: i,
                    value: {move || entry(i).value},
                    selected: {move || at.get() == Some(i)},
                    {move || entry(i).label}
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "font_size_tests.rs"]
mod tests;
