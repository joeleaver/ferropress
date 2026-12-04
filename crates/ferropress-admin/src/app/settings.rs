//! The Settings view (the forms drawer): the site settings, one plugin's
//! config, or the active theme's options (the Appearance screen). All three are
//! the same schema-driven form; only the endpoint differs, chosen by
//! [`SettingsTarget`].

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use ferropress_form_view::{FormValues, OnFormChange, OnPickMedia, SchemaForm};
use ferropress_render_form::{FormSchema, SettingRefs};

use super::{AuthCtx, Load, View, api};

/// What the shared settings form is editing: the first-party site settings, or a
/// specific plugin's config. The `Settings` view + its load/save switch on this, so
/// one FormSchemaRenderer serves both surfaces (the plugin config is a pure addition
/// — no new form-rendering code).
#[derive(Clone, PartialEq)]
pub(super) enum SettingsTarget {
    Site,
    Plugin {
        id: String,
        name: String,
    },
    /// The active theme's options. `label` names the theme once the form has loaded
    /// (empty until then): the server decides which theme is active.
    Theme {
        label: String,
    },
}

/// The screen's state. All signals, so it is `Copy`.
///
/// The loaded schema and a `FormValues` handle (the live map the form writes
/// and Save reads) live in signals, so the view mounts them and Save reads
/// the same `FormValues` back.
#[derive(Clone, Copy)]
pub(super) struct SettingsScreen {
    load: Signal<Load>,
    schema: Signal<Option<FormSchema>>,
    values: Signal<Option<FormValues>>,
    saving: Signal<bool>,
    /// What the form is editing (site or a plugin), so its chrome, load and
    /// save target the right endpoint. The nav reads it to mark its entry.
    pub(super) target: Signal<SettingsTarget>,
    /// The resolved references for the form's id-valued widgets (EntityRef
    /// options + MediaPicker thumbnail URLs), set alongside the schema and
    /// values on load and save.
    refs: Signal<SettingRefs>,
    /// The host media picker handed to the form (see `app`).
    on_pick_media: Signal<OnPickMedia>,
    notice: Signal<String>,
    toast: Signal<bool>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl SettingsScreen {
    pub(super) fn new(
        notice: Signal<String>,
        toast: Signal<bool>,
        view: Signal<View>,
        auth: AuthCtx,
        on_pick_media: Signal<OnPickMedia>,
    ) -> Self {
        SettingsScreen {
            load: Signal::new(Load::Loading),
            schema: Signal::new(None),
            values: Signal::new(None),
            saving: Signal::new(false),
            target: Signal::new(SettingsTarget::Site),
            refs: Signal::new(SettingRefs::default()),
            on_pick_media,
            notice,
            toast,
            view,
            auth,
        }
    }

    /// Switch to the Settings view for the SITE settings and (re)load its
    /// schema + values.
    pub(super) fn open_site(self) {
        self.notice.set(String::new());
        self.target.set(SettingsTarget::Site);
        self.view.set(View::Settings);
        self.fetch(SettingsTarget::Site);
    }

    /// Switch to the Settings view for a specific PLUGIN's config and (re)load
    /// it. The exact same form pipeline as the site settings; only the
    /// endpoint differs.
    pub(super) fn open_plugin(self, id: String, name: String) {
        self.notice.set(String::new());
        let t = SettingsTarget::Plugin { id, name };
        self.target.set(t.clone());
        self.view.set(View::Settings);
        self.fetch(t);
    }

    /// Switch to the Appearance screen: the active theme's own options, in the same
    /// form pipeline as the site settings.
    pub(super) fn open_appearance(self) {
        self.notice.set(String::new());
        let t = SettingsTarget::Theme {
            label: String::new(),
        };
        self.target.set(t.clone());
        self.view.set(View::Settings);
        self.fetch(t);
    }

    /// Fetch the schema + current values for `target` (site, a plugin or the theme). On
    /// success stores the schema + a fresh `FormValues` handle. A 401 routes
    /// back to login; any other failure shows the error state.
    fn fetch(self, target: SettingsTarget) {
        let SettingsScreen {
            load,
            schema,
            values,
            refs,
            auth,
            target: current,
            ..
        } = self;
        load.set(Load::Loading);
        spawn_local(async move {
            let result = match &target {
                SettingsTarget::Site => api::get_settings().await,
                SettingsTarget::Plugin { id, .. } => api::get_plugin_settings(id).await,
                SettingsTarget::Theme { .. } => api::get_theme_settings().await.map(|dto| {
                    current.set(SettingsTarget::Theme { label: dto.label });
                    dto.settings
                }),
            };
            match result {
                Ok(dto) => {
                    // Set refs + schema BEFORE flipping to Ready so the form mounts with
                    // its picker options in place (the mount reads all three).
                    refs.set(dto.refs);
                    schema.set(Some(dto.schema));
                    values.set(Some(FormValues::new(dto.values)));
                    load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(_)) => load.set(Load::Error),
            }
        });
    }

    /// Persist the form to the current target: snapshot the live
    /// `FormValues`, PUT it to the site or plugin endpoint, and on success
    /// stamp the save toast and re-seed the form from the server's validated
    /// and normalized (e.g. clamped) values. A 401 routes back to login; a
    /// validation error (400) surfaces its message.
    fn save(self) {
        let SettingsScreen {
            values,
            refs,
            saving,
            target,
            notice,
            toast,
            auth,
            ..
        } = self;
        let target = target.get();
        if saving.get() {
            return;
        }
        let Some(form) = values.get() else {
            return;
        };
        let snapshot = form.snapshot();
        notice.set(String::new());
        saving.set(true);
        spawn_local(async move {
            let result = match &target {
                SettingsTarget::Site => api::put_settings(snapshot).await,
                SettingsTarget::Plugin { id, .. } => api::put_plugin_settings(id, snapshot).await,
                SettingsTarget::Theme { .. } => api::put_theme_settings(snapshot)
                    .await
                    .map(|dto| dto.settings),
            };
            saving.set(false);
            match result {
                Ok(dto) => {
                    // Re-seed from the server's normalized values so the form shows the
                    // authoritative result (a clamped number, a dropped unknown key). Refs
                    // are re-seeded too (a newly-referenced media resolves its thumbnail);
                    // set refs before values so the re-mount has them.
                    refs.set(dto.refs);
                    values.set(Some(FormValues::new(dto.values)));
                    toast.set(true);
                    TimeoutFuture::new(1600).await;
                    toast.set(false);
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(e)) => notice.set(e),
            }
        });
    }
}

/// The Settings view: masthead (back to Plugins for a plugin's form, Save),
/// heading, and the schema-driven form once loaded.
#[component]
pub(super) fn settings_view(screen: SettingsScreen) -> NodeHandle {
    let SettingsScreen {
        load: settings_load,
        schema: settings_schema,
        values: settings_values,
        saving: settings_saving,
        target: settings_target,
        refs: settings_refs,
        on_pick_media,
        notice,
        view,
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
                    button {
                        class: "btn btn--primary",
                        style: "width:auto",
                        onclick: move || screen.save(),
                        {move || if settings_saving.get() { "Saving\u{2026}" } else { "Save changes" }}
                    }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title",
                        {move || heading(&settings_target.get())}
                    }
                    span { class: "galley__count",
                        {move || match settings_target.get() {
                            SettingsTarget::Site => "site configuration".to_owned(),
                            SettingsTarget::Plugin { .. } => "plugin configuration".to_owned(),
                            SettingsTarget::Theme { label } if label.is_empty() => {
                                "theme options".to_owned()
                            }
                            SettingsTarget::Theme { label } => format!("options of {label}"),
                        }}
                    }
                }
                if !notice.get().is_empty() {
                    div { class: "galley__state err", {move || notice.get()} }
                }
                if matches!(settings_load.get(), Load::Loading) {
                    div { class: "galley__state", "Opening the forms drawer\u{2026}" }
                }
                if matches!(settings_load.get(), Load::Error) {
                    div { class: "galley__state err", "Settings are unavailable right now." }
                }
                // Mount the schema-driven form once loaded. A bare reactive
                // `match` (Rule 14) so it builds when the async GET resolves; the
                // same `FormValues` handle is read back by Save.
                match (settings_load.get(), settings_schema.get(), settings_values.get()) {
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
                        // No-op (MF15): the settings/plugin-config view has no
                        // dirty guard today (unlike the menu/term editors' own
                        // beforeunload wiring); this only keeps the call site
                        // compiling against the new required prop.
                        notify: OnFormChange::default(),
                    },
                    _ => span {},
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
