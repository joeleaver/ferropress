//! The Style menu on the layout, cell, image, gallery and button cards
//! (`design/revamp/figure.css`, `.figcard__style`): the block styles the active theme
//! declares for the block's kind, by label, and None. A block that wears a style the
//! theme doesn't declare (one from a theme since switched away from) keeps it, and the
//! menu lists it as "<name> (not in this theme)" (or "(not for this block in this
//! theme)" when the theme declares it for other kinds), marked: the page shows the block
//! without it until a theme that has it is active again. The menu shows only when
//! there is something to choose or something to see: the theme declares a style for
//! the kind, or the block already wears one.

use std::rc::Rc;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use ferropress_editor_bridge::style_edit::set_style;
use rinch_web::NodeViewCtx;

use crate::api::{self, BlockStyleOption};
use crate::app::AuthCtx;

/// The active theme's block styles, loaded when an editor view opens.
pub(in crate::app) type BlockStyles = Signal<Vec<BlockStyleOption>>;

/// Fetch the active theme's block styles into a new [`BlockStyles`]: each time an
/// editor view opens, as the theme can be switched or edited in between. A 401 routes
/// to login; any other failure leaves the list empty (the menu then offers only None
/// and what the block already wears, and the server still checks a save).
pub(in crate::app) fn load(auth: AuthCtx) -> BlockStyles {
    let styles = Signal::new(Vec::new());
    spawn_local(async move {
        match api::list_block_styles().await {
            Ok(list) => styles.set(list),
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
    styles
}

/// One entry of the menu: the name stored (`""` for none) and what it reads.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StyleChoice {
    pub value: String,
    pub label: String,
}

/// The menu for a block of kind `kind` wearing `current`: None, the theme's styles for
/// the kind, and `current` when the theme lacks it. Empty when there is nothing to
/// show (the menu is then left out).
pub(super) fn style_choices(
    styles: &[BlockStyleOption],
    kind: &str,
    current: Option<&str>,
) -> Vec<StyleChoice> {
    let declared: Vec<&BlockStyleOption> = styles
        .iter()
        .filter(|s| s.blocks.iter().any(|b| b == kind))
        .collect();
    if declared.is_empty() && current.is_none() {
        return Vec::new();
    }
    let mut out = vec![StyleChoice {
        value: String::new(),
        label: "None".to_owned(),
    }];
    out.extend(declared.iter().map(|s| StyleChoice {
        value: s.name.clone(),
        label: if s.label.is_empty() {
            s.name.clone()
        } else {
            s.label.clone()
        },
    }));
    if let Some(name) = current.filter(|c| !declared.iter().any(|s| s.name == *c)) {
        // A style the theme declares for other kinds of block, but not this one.
        let elsewhere = styles.iter().any(|s| s.name == name);
        out.push(StyleChoice {
            value: name.to_owned(),
            label: if elsewhere {
                format!("{name} (not for this block in this theme)")
            } else {
                format!("{name} (not in this theme)")
            },
        });
    }
    out
}

/// Whether the block wears a style the theme doesn't declare for its kind.
pub(super) fn style_missing(
    styles: &[BlockStyleOption],
    kind: &str,
    current: Option<&str>,
) -> bool {
    current.is_some_and(|c| {
        !styles
            .iter()
            .any(|s| s.name == c && s.blocks.iter().any(|b| b == kind))
    })
}

/// Where the menu sits: in a card's bar, or as a field of a layout's panel.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Placing {
    #[default]
    Bar,
    Field,
}

/// A style edit: the name picked, or `None` for none.
pub(super) type SetStyle = Rc<dyn Fn(Option<String>)>;

/// The Style menu for a block of kind `kind` (a `type_name`) whose style is `current`.
#[component]
pub(super) fn style_menu(
    placing: Placing,
    kind: &'static str,
    styles: BlockStyles,
    read_only: Memo<bool>,
    current: Memo<Option<String>>,
    set: SetStyle,
) -> NodeHandle {
    let choices = Memo::new(move || style_choices(&styles.get(), kind, current.get().as_deref()));
    let missing = Memo::new(move || style_missing(&styles.get(), kind, current.get().as_deref()));
    // Which entry is the block's: an option marks itself selected by its place, so the
    // mark holds whichever arrives last, the list (loaded) or the block's style.
    let at = Memo::new(move || {
        let now = current.get().unwrap_or_default();
        choices.get().iter().position(|c| c.value == now)
    });
    let class = match placing {
        Placing::Bar => "figcard__style",
        Placing::Field => "lyfield",
    };
    rsx! {
        label { class: class,
            // Left out while there is nothing to choose or see.
            style: {move || if choices.get().is_empty() { "display:none" } else { "" }},
            "Style"
            select {
                disabled: {move || read_only.get()},
                data-missing: {move || if missing.get() { "true" } else { "false" }},
                title: {move || if missing.get() {
                    "This theme has no such style; the block shows without it until a theme that has it is active"
                } else { "" }},
                oninput: move |v: String| set((!v.is_empty()).then_some(v)),
                // Each option by its place, its value and label read from the list, so
                // a list that changes (loaded, or the block's style no longer listed)
                // redraws only what differs.
                for i in 0..choices.get().len() {
                    option {
                        key: i,
                        value: {move || entry(choices, i).value},
                        selected: {move || at.get() == Some(i)},
                        {move || entry(choices, i).label}
                    }
                }
            }
        }
    }
}

/// The `i`th entry of the menu, or an empty one while the list is shorter.
fn entry(choices: Memo<Vec<StyleChoice>>, i: usize) -> StyleChoice {
    choices.get().get(i).cloned().unwrap_or(StyleChoice {
        value: String::new(),
        label: String::new(),
    })
}

/// The Style menu in the bar of a figure card (an image, a gallery, a button): its
/// block's style, changed through the card ([`super::apply`]: one undo step, or why
/// not in `error`).
pub(super) fn card_style(
    scope: &mut RenderScope,
    ctx: &NodeViewCtx,
    kind: &'static str,
    styles: BlockStyles,
    error: Signal<String>,
) -> NodeHandle {
    let current = {
        let ctx = ctx.clone();
        Memo::new(move || super::current(&ctx).and_then(|b| b.style))
    };
    let set: SetStyle = {
        let ctx = ctx.clone();
        Rc::new(move |style: Option<String>| {
            super::apply(&ctx, error, |b| set_style(b, style.as_deref()))
        })
    };
    style_menu(
        scope,
        Placing::Bar,
        kind,
        styles,
        ctx.read_only,
        current,
        set,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Vec<BlockStyleOption> {
        let style = |name: &str, label: &str, blocks: &[&str]| BlockStyleOption {
            name: name.to_owned(),
            label: label.to_owned(),
            blocks: blocks.iter().map(|b| (*b).to_owned()).collect(),
        };
        vec![
            style("card", "Card", &["layout", "cell"]),
            style("outline", "", &["button"]),
        ]
    }

    fn labels(c: &[StyleChoice]) -> Vec<&str> {
        c.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn the_menu_offers_the_kinds_styles_and_none() {
        assert_eq!(
            labels(&style_choices(&theme(), "cell", None)),
            ["None", "Card"]
        );
        // A style with no label reads as its name.
        let button = style_choices(&theme(), "button", Some("outline"));
        assert_eq!(labels(&button), ["None", "outline"]);
        assert_eq!(button[1].value, "outline");
        assert!(!style_missing(&theme(), "button", Some("outline")));
    }

    #[test]
    fn nothing_to_choose_and_nothing_worn_leaves_the_menu_out() {
        assert!(style_choices(&theme(), "image", None).is_empty());
        assert!(style_choices(&[], "cell", None).is_empty());
    }

    #[test]
    fn a_style_the_theme_lacks_is_kept_and_marked() {
        let image = style_choices(&theme(), "image", Some("rounded"));
        assert_eq!(labels(&image), ["None", "rounded (not in this theme)"]);
        assert!(style_missing(&theme(), "image", Some("rounded")));
        // Declared, but for other kinds: still not this theme's for an image.
        assert!(style_missing(&theme(), "image", Some("card")));
        assert_eq!(
            labels(&style_choices(&theme(), "image", Some("card"))),
            ["None", "card (not for this block in this theme)"]
        );
    }
}
