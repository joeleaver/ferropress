//! The Appearance screen's line under each theme option
//! (`design/appearance-reset-mockup.html`): whether the value is the theme's default or
//! one the owner saved, whether it has an unsaved edit, what the default is, and, for a
//! saved option, a "Reset to default" button named for its option.
//!
//! It is handed to the shared form as a [`FieldAside`], so the form's widget dispatch
//! stays the one in `ferropress-form-view`. The words and states come from
//! [`theme_model`](super::theme_model).

use rinch::prelude::*;
use serde_json::{Map, Value};

use ferropress_form_view::FieldAside;
use ferropress_render_form::Field;

use super::SettingsScreen;
use super::theme_model::{describe_default, option_state, reset_name, reset_text};

/// The id of option `key`'s line, focused after its reset (the button it held is gone).
pub(super) fn line_id(key: &str) -> String {
    format!("setstate-{key}")
}

/// The [`FieldAside`] for the theme options form: one line per option, tracking the
/// screen's `saved` list and the field's live value.
pub(super) fn theme_aside(screen: SettingsScreen) -> FieldAside {
    FieldAside::new(move |__scope, field, state| Some(option_line(__scope, screen, field, state)))
}

/// One option's line. `state` is the field's live value, so an edit shows as it is typed.
fn option_line(
    __scope: &mut RenderScope,
    screen: SettingsScreen,
    field: &Field,
    state: Signal<Value>,
) -> NodeHandle {
    let SettingsScreen {
        saved,
        form,
        saving,
        ..
    } = screen;
    let key = field.key.clone();
    let label = field.label.clone();
    let default = describe_default(field);

    // Measured against the baseline of the form this line belongs to (the values the
    // server last sent for the theme).
    let current = {
        let key = key.clone();
        Memo::new(move || {
            let (saved, state) = (saved.get(), state.get());
            form.with(|f| {
                let empty = Map::new();
                let baseline = f.as_ref().map_or(&empty, |f| &f.baseline);
                option_state(&key, &saved, baseline, &state)
            })
        })
    };
    let is_saved = Memo::new(move || current.get().saved);
    let edited = Memo::new(move || current.get().edited);

    // The button's accessible name, recomputed as an edit comes and goes.
    let (name_label, name_default) = (label.clone(), default.clone());
    let reset = {
        let (key, label, default) = (key.clone(), label.clone(), default.clone());
        move || screen.reset(key.clone(), label.clone(), default.clone())
    };
    // Each part is built once and shown or hidden by class (`is-hidden` is
    // `display:none`, so a hidden part is out of the accessibility tree too).
    let shown = |base: &'static str, show: bool| {
        if show {
            base.to_owned()
        } else {
            format!("{base} is-hidden")
        }
    };

    rsx! {
        p {
            id: line_id(&key),
            tabindex: "-1",
            class: {move || if is_saved.get() { "setstate setstate--saved" } else { "setstate" }},
            span {
                span { class: "setstate__mark", aria-hidden: "true" }
                {move || if is_saved.get() { "Saved by you" } else { "Theme default" }}
            }
            span {
                class: {move || shown("setstate__edit", edited.get())},
                "Unsaved edit"
            }
            // The value shown is the default when the option is neither saved nor edited,
            // so the default is spelled out only when it differs from what is shown.
            span {
                class: {move || shown("setstate__default", is_saved.get() || edited.get())},
                "Default: "
                b { {default} }
            }
            button {
                r#type: "button",
                class: {move || shown("setstate__reset", is_saved.get())},
                aria-label: {|| reset_name(&name_label, &name_default, edited.get())},
                disabled: {move || saving.get()},
                onclick: reset,
                {move || reset_text(edited.get())}
            }
        }
    }
}
