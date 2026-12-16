//! The Settings screen's markup: the page bar (back to Plugins for a plugin's form,
//! the theme editor for Appearance, Save), then the schema-driven form at reading
//! width (see the parent module for the state and the writes).

use rinch::prelude::*;

use ferropress_form_view::{FieldAside, OnFormChange, SchemaForm};

use super::super::session::is_admin;
use super::super::themes::ThemeRoute;
use super::super::{Load, View};
use super::{SettingsScreen, SettingsTarget, field_error, theme_line};

/// Open the theme editor's list, by its address.
fn open_theme_editor() {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_hash(&ThemeRoute::List.to_hash());
    }
}

/// The Settings view: masthead (back to Plugins for a plugin's form, Save),
/// heading, and the schema-driven form once loaded.
#[component]
pub(in super::super) fn settings_view(screen: SettingsScreen) -> NodeHandle {
    let SettingsScreen {
        load: settings_load,
        schema: settings_schema,
        form: settings_form,
        saving: settings_saving,
        target: settings_target,
        refs: settings_refs,
        on_pick_media,
        notice,
        view,
        announce,
        auth,
        ..
    } = screen;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    // A plugin's form is nested under Plugins: back to it.
                    // Site settings is a top-level screen (the nav).
                    if matches!(settings_target.get(), SettingsTarget::Plugin { .. }) {
                        button {
                            class: "btn btn--quiet",
                            onclick: move || {
                                notice.set(String::new());
                                view.set(View::Plugins);
                            },
                            "\u{2190} Plugins"
                        }
                        span { class: "masthead__sep", "\u{00B7}" }
                    }
                    span { class: "masthead__here",
                        {move || heading(&settings_target.get())}
                    }
                    span { class: "masthead__spacer" }
                    // Appearance leads on to the theme editor, for Administrators
                    // (the server's `ManageThemes`). Its address routes it
                    // (`nav_bar::install_hash_routing`).
                    if matches!(settings_target.get(), SettingsTarget::Theme { .. }) && is_admin(&auth.me_user.get()) {
                        button {
                            class: "btn btn--quiet",
                            r#type: "button",
                            onclick: open_theme_editor,
                            "Theme editor"
                        }
                    }
                    // Disabled until the target's own form has loaded (issue #92); `save`
                    // checks the same itself, so a click that races the flag does nothing.
                    // And disabled while the form matches what was loaded: nothing to save.
                    button {
                        class: "btn btn--primary",
                        style: "width:auto",
                        disabled: {move || settings_saving.get() || !screen.can_save()},
                        onclick: move || screen.save(),
                        {move || if settings_saving.get() { "Saving\u{2026}" } else { "Save changes" }}
                    }
                }
            }
            div { class: "wrap formpage",
                // Which theme's options these are (the page bar says "Appearance").
                if !lede(&settings_target.get()).is_empty() {
                    p { class: "formpage__lede", {move || lede(&settings_target.get())} }
                }
                if !notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
                }
                if matches!(settings_load.get(), Load::Loading) {
                    div { class: "galley__state", "Loading\u{2026}" }
                }
                if matches!(settings_load.get(), Load::Error) {
                    div { class: "galley__state err", "Settings are unavailable right now." }
                }
                // Mount the schema-driven form once loaded. A bare reactive
                // `match` (Rule 14) so it builds when the async GET resolves; the
                // same `FormValues` handle is read back by Save.
                match (
                    settings_load.get(),
                    settings_schema.get(),
                    settings_form.get().map(|f| f.values),
                ) {
                    // A theme that declares no options: say so, and where themes are switched.
                    (Load::Ready, Some(schema), Some(_)) if schema.sections.is_empty() => div {
                        class: "galley__state",
                        "This theme has no options of its own. Switch themes under Settings."
                    },
                    (Load::Ready, Some(schema), Some(values)) => SchemaForm {
                        schema: schema,
                        values: values,
                        refs: settings_refs.get(),
                        media_picker: on_pick_media.get(),
                        // Every field write re-reads whether there is anything to save.
                        notify: OnFormChange::new(move || screen.edited.update(|n| *n += 1)),
                        // The theme's options get their saved-or-default line and Reset;
                        // the site settings get the reason a Save was refused under the
                        // field it names; plugin forms get nothing under their fields.
                        aside: match settings_target.get() {
                            SettingsTarget::Theme { .. } => theme_line::theme_aside(screen),
                            SettingsTarget::Site => field_error::error_aside(screen.field_error),
                            SettingsTarget::Plugin { .. } => FieldAside::default(),
                        },
                    },
                    _ => span {},
                }
                // What a reset just did, for assistive tech (the line it changed is
                // visible already).
                div { class: "sr-only", role: "status", aria-live: "polite",
                    {move || announce.get()}
                }
            }
        }
    }
}

/// The screen's title for `target`.
fn heading(target: &SettingsTarget) -> String {
    match target {
        SettingsTarget::Site => "Settings".to_owned(),
        SettingsTarget::Plugin { name, .. } => name.clone(),
        SettingsTarget::Theme { .. } => "Appearance".to_owned(),
    }
}

/// The line under the page bar: which theme Appearance is editing, once known.
/// Empty for the site and plugin forms (the page bar names them).
fn lede(target: &SettingsTarget) -> String {
    match target {
        SettingsTarget::Theme { label } if !label.is_empty() => {
            format!("Options of the {label} theme.")
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_named_theme_gets_a_lede() {
        assert_eq!(lede(&SettingsTarget::Site), "");
        assert_eq!(
            lede(&SettingsTarget::Theme {
                label: String::new()
            }),
            ""
        );
        assert_eq!(
            lede(&SettingsTarget::Theme {
                label: "Letterpress".into()
            }),
            "Options of the Letterpress theme."
        );
        let plugin = SettingsTarget::Plugin {
            id: "seo".into(),
            name: "SEO".into(),
        };
        assert_eq!(lede(&plugin), "");
        assert_eq!(heading(&plugin), "SEO");
    }
}
