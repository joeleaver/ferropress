//! The toolbar's text-colour menu (`design/revamp/color.html`): an "A" over a bar in the
//! colour of the text at the caret, opening a menu of the colours the active theme
//! declares, by label and swatch, and "Default colour" for the theme's own. A choice
//! colours the selected words, or what is typed next at a caret, as one undoable step
//! ([`color_edit`](super::color_edit)).
//!
//! Text keeps colours the menu doesn't offer, and the menu shows them, checked: an exact
//! colour an import kept ("#33cccc (imported)"), and the name of a colour from a theme
//! since switched away from ("forest (not in this theme)"), which the site shows as
//! normal text until a theme that has it is active. The button is left out when there is
//! nothing to choose or see: the theme declares no colours and the text has none.
//!
//! The editor draws a theme colour through `--fp-color-NAME`, which [`color_vars`]
//! defines from the swatches on the editor view.

use rinch::prelude::*;
use rinch_editor_core::Selection;
use rinch_web::EditorHandle;
use wasm_bindgen_futures::spawn_local;

use super::super::AuthCtx;
use super::color_edit::{Current, current, recolor};
use crate::api::{self, ColorOption};

/// The active theme's text colours, loaded when an editor view opens.
pub(in crate::app) type Colors = Signal<Vec<ColorOption>>;

/// Fetch the active theme's colours into a new [`Colors`], each time an editor view
/// opens, as the theme can be switched or edited in between. A 401 routes to login; any
/// other failure leaves the list empty (the menu then shows only what the text has).
pub(in crate::app) fn load(auth: AuthCtx) -> Colors {
    let colors = Signal::new(Vec::new());
    spawn_local(async move {
        match api::list_colors().await {
            Ok(list) => colors.set(checked_colors(list)),
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
    colors
}

/// The colours the server sent whose name and swatch hold (lowercase letters; `#rrggbb`).
/// The server checks both when it loads the theme; they are checked again here, once,
/// because every use writes them into a style (the editor's variables, the button's bar,
/// the menu's chips), and anything else is left out rather than written there.
fn checked_colors(list: Vec<ColorOption>) -> Vec<ColorOption> {
    list.into_iter()
        .filter(|c| ferropress_core::block::is_color_name(&c.name) && is_swatch(&c.swatch))
        .collect()
}

/// The CSS that lets the editor draw each theme colour in its swatch: a
/// `--fp-color-NAME` for each, of the colours [`load`] kept.
pub(in crate::app) fn color_vars(colors: &[ColorOption]) -> String {
    colors
        .iter()
        .map(|c| format!("--fp-color-{}:{};", c.name, c.swatch))
        .collect()
}

fn is_swatch(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What an entry of the menu is, beyond its colour.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    /// "Default colour" or a colour the theme declares.
    #[default]
    Offered,
    /// An exact colour the text has (kept by an import).
    Imported,
    /// The name of a colour the active theme doesn't declare.
    Missing,
}

/// One entry of the menu: the colour stored (`""` for the theme's own), what it reads,
/// and its chip's background (`""`: none).
#[derive(Clone, Debug, Default, PartialEq)]
struct Choice {
    value: String,
    label: String,
    chip: String,
    kind: Kind,
}

/// The menu's entries over text of colour `now`. Empty when there is nothing to choose
/// or see (the button is then left out).
fn choices(colors: &[ColorOption], now: &Current) -> Vec<Choice> {
    if colors.is_empty() && matches!(now, Current::Nothing | Current::One(None)) {
        return Vec::new();
    }
    let mut out = vec![Choice {
        label: "Default colour".to_owned(),
        ..Choice::default()
    }];
    out.extend(colors.iter().map(|c| Choice {
        value: c.name.clone(),
        label: if c.label.is_empty() {
            c.name.clone()
        } else {
            c.label.clone()
        },
        chip: c.swatch.clone(),
        kind: Kind::Offered,
    }));
    if let Current::One(Some(color)) = now {
        if color.starts_with('#') {
            out.push(Choice {
                value: color.clone(),
                label: format!("{color} (imported)"),
                chip: color.clone(),
                kind: Kind::Imported,
            });
        } else if !colors.iter().any(|c| c.name == *color) {
            out.push(Choice {
                value: color.clone(),
                label: format!("{color} (not in this theme)"),
                chip: String::new(),
                kind: Kind::Missing,
            });
        }
    }
    out
}

/// Which entry is the text's colour, by its place: `None` for text of several colours.
fn checked(list: &[Choice], now: &Current) -> Option<usize> {
    match now {
        Current::Nothing => Some(0),
        Current::Mixed => None,
        Current::One(color) => {
            let color = color.as_deref().unwrap_or_default();
            list.iter().position(|c| c.value == color)
        }
    }
}

/// The button's bar: the colour of the text at the caret, as the editor draws it
/// (`""`: the theme's own, or several).
fn bar(colors: &[ColorOption], now: &Current) -> String {
    match now {
        Current::One(Some(color)) if color.starts_with('#') => color.clone(),
        Current::One(Some(name)) => colors
            .iter()
            .find(|c| c.name == *name)
            .map(|c| c.swatch.clone())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The text-colour button and its menu for the editor in `editor`; `tick` is its
/// change tick.
#[component]
pub(super) fn color_menu(
    editor: Signal<EditorHandle>,
    tick: Signal<u64>,
    colors: Colors,
) -> NodeHandle {
    let open = Signal::new(false);
    // The selection the menu was opened over, given back to the editor before a choice
    // applies (the menu takes focus).
    let target = Signal::new(Option::<Selection>::None);
    let now = Memo::new(move || {
        tick.get();
        current(&editor.get().state())
    });
    let list = Memo::new(move || choices(&colors.get(), &now.get()));
    let at = Memo::new(move || checked(&list.get(), &now.get()));
    let entry = move |i: usize| list.get().get(i).cloned().unwrap_or_default();
    let close = move || {
        open.set(false);
        editor.get().focus();
    };
    let toggle = move || {
        if open.get() {
            close();
        } else {
            target.set(Some(editor.get().selection()));
            open.set(true);
        }
    };
    let choose = move |i: usize| {
        let value = entry(i).value;
        let handle = editor.get();
        if let Some(range) = target.get() {
            handle.set_selection(range);
        }
        handle.update(|state| recolor(state, (!value.is_empty()).then_some(value.as_str())));
        tick.update(|t| *t += 1);
        close();
    };
    let title = Memo::new(move || match now.get() {
        Current::One(Some(color)) => {
            let label = list
                .get()
                .into_iter()
                .find(|c| c.value == color && c.kind == Kind::Offered)
                .map_or(color, |c| c.label);
            format!("Text colour: {label}")
        }
        Current::Mixed => "Text colour: several".to_owned(),
        _ => "Text colour".to_owned(),
    });

    rsx! {
        div {
            class: "colorpick",
            style: {move || if list.get().is_empty() { "display:none" } else { "" }},
            Popover {
                opened_fn: move || open.get(),
                onclose: close,
                position: "bottom-start",
                width: "15rem",
                PopoverTarget {
                    button {
                        class: "tool tool--color",
                        title: {move || title.get()},
                        aria-label: {move || title.get()},
                        aria-haspopup: "menu",
                        aria-expanded: {move || if open.get() { "true" } else { "false" }},
                        disabled: {move || now.get() == Current::Nothing},
                        onclick: toggle,
                        b { "A" }
                        span {
                            class: {move || if bar(&colors.get(), &now.get()).is_empty() {
                                "tool__bar tool__bar--none"
                            } else { "tool__bar" }},
                            style: {move || {
                                let c = bar(&colors.get(), &now.get());
                                if c.is_empty() { String::new() } else { format!("background:{c}") }
                            }},
                        }
                    }
                }
                PopoverDropdown {
                    div { class: "colormenu", role: "menu", aria-label: "Text colour",
                        // Each by its place, its value and look read from the list, so a
                        // list that changes (loaded, or the caret moved) redraws only what
                        // differs.
                        for i in 0..list.get().len() {
                            button {
                                key: i,
                                role: "menuitemradio",
                                aria-checked: {move || if at.get() == Some(i) { "true" } else { "false" }},
                                data-missing: {move || if entry(i).kind == Kind::Missing { "true" } else { "false" }},
                                onclick: move || choose(i),
                                span {
                                    class: {move || if entry(i).chip.is_empty() {
                                        "colormenu__chip colormenu__chip--none"
                                    } else { "colormenu__chip" }},
                                    style: {move || {
                                        let chip = entry(i).chip;
                                        if chip.is_empty() { String::new() } else { format!("background:{chip}") }
                                    }},
                                }
                                {move || entry(i).label}
                            }
                        }
                        if list.get().iter().any(|c| c.kind == Kind::Missing) {
                            p { class: "colormenu__note",
                                "This theme has no such colour; the site shows the words as normal text until a theme that has it is active."
                            }
                        }
                        if list.get().iter().any(|c| c.kind == Kind::Imported) {
                            p { class: "colormenu__note", "Kept as the post had it." }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "color_tests.rs"]
mod tests;
