//! The read-more card (`design/revamp/more.html`): a dashed rule across the sheet with
//! the break's name on it, where a listing stops showing the post, and a bar with the
//! break's own link text and Remove. The text is kept when the field loses focus (or on
//! Enter), so it is one undo step; text a save would refuse is refused there, saying why.

use ferropress_editor_bridge::more_edit::{more_text, set_more_text};
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::{apply, current};

/// The break's link text now; empty for the theme's words, or while it can't be read.
fn text(ctx: &NodeViewCtx) -> String {
    current(ctx)
        .as_ref()
        .and_then(|b| more_text(b).map(str::to_owned))
        .unwrap_or_default()
}

#[component]
pub(super) fn more_card(ctx: NodeViewCtx) -> NodeHandle {
    let error = Signal::new(String::new());
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let now = {
        let ctx = ctx.clone();
        Memo::new(move || text(&ctx))
    };
    let remover = ctx.clone();
    let set = {
        let ctx = ctx.clone();
        move |v: String| apply(&ctx, error, |b| set_more_text(b, &v))
    };
    rsx! {
        figure { class: "figcard mrcard",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            div { class: "mrcard__rule", span { class: "mrcard__name", "Read more" } }
            p { class: "mrcard__hint",
                "Listings show the post up to here, then a link to the rest."
            }
            div { class: "figcard__bar",
                span { "Link text" }
                input {
                    r#type: "text",
                    aria-label: "Read more link text",
                    placeholder: "The theme\u{2019}s words (Continue reading)",
                    aria-invalid: {move || if error.get().is_empty() { "false" } else { "true" }},
                    disabled: {move || read_only.get()},
                    value: {move || now.get()},
                    oninput: move |_v: String| error.set(String::new()),
                    onchange: move |v: String| set(v),
                }
                span { class: "figcard__spacer" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()},
                    onclick: move || { remover.delete(); }, "Remove" }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}
