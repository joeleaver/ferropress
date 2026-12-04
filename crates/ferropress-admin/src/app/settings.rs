//! The Settings view (the forms drawer): the site settings, one plugin's
//! config, or the active theme's options (the Appearance screen). All three are
//! the same schema-driven form; only the endpoint differs, chosen by
//! [`SettingsTarget`].
//!
//! The theme's options also show, under each field, whether it holds the owner's saved
//! value or the theme's default, with a Reset for a saved one ([`theme_line`], its words
//! and rules in [`theme_model`]). A theme Save sends only the edited options, so one the
//! owner never touched keeps following the theme's default.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use serde_json::{Map, Value};
use wasm_bindgen_futures::spawn_local;

use ferropress_form_view::{FieldAside, FormValues, OnFormChange, OnPickMedia, SchemaForm};
use ferropress_render_form::{FormSchema, SettingRefs};

use super::{AuthCtx, Load, View, api, focus_field};

mod theme_line;
mod theme_model;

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
    /// Theme options only: the values the server last sent (what an unsaved edit is
    /// measured against, and what a theme Save diffs to send only the edits).
    baseline: Signal<Map<String, Value>>,
    /// Theme options only: the keys the server lists as saved by the owner.
    saved: Signal<Vec<String>>,
    /// The polite live region's text: what a reset just did.
    announce: Signal<String>,
    /// Bumped by every load. A Save or Reset remembers it and drops its answer if a
    /// load happened meanwhile (the owner left, maybe came back): the answer belongs to
    /// a form that is gone, and the fresh load is already the server's state.
    opened: Signal<u64>,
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
            baseline: Signal::new(Map::new()),
            saved: Signal::new(Vec::new()),
            announce: Signal::new(String::new()),
            opened: Signal::new(0),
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
            baseline,
            saved,
            announce,
            opened,
            ..
        } = self;
        opened.update(|n| *n += 1);
        load.set(Load::Loading);
        announce.set(String::new());
        spawn_local(async move {
            let result = match &target {
                SettingsTarget::Site => api::get_settings().await,
                SettingsTarget::Plugin { id, .. } => api::get_plugin_settings(id).await,
                SettingsTarget::Theme { .. } => api::get_theme_settings().await.map(|dto| {
                    current.set(SettingsTarget::Theme { label: dto.label });
                    saved.set(dto.saved);
                    dto.settings
                }),
            };
            match result {
                Ok(dto) => {
                    // Set refs + schema BEFORE flipping to Ready so the form mounts with
                    // its picker options in place (the mount reads all three).
                    baseline.set(dto.values.clone());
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
    /// and normalized (e.g. clamped) values. A theme Save sends only the options
    /// edited since the last read ([`theme_model::edits`]), so untouched options stay
    /// at the theme's default rather than being saved as it. A 401 routes back to
    /// login; a validation error (400) surfaces its message.
    fn save(self) {
        let SettingsScreen {
            values,
            refs,
            saving,
            target,
            notice,
            toast,
            auth,
            baseline,
            saved,
            announce,
            opened,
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
        let form_load = opened.get();
        notice.set(String::new());
        announce.set(String::new());
        saving.set(true);
        spawn_local(async move {
            // `theme_saved` is the theme's `saved` list (None for the site and plugins).
            let result = match &target {
                SettingsTarget::Site => api::put_settings(snapshot).await.map(|dto| (dto, None)),
                SettingsTarget::Plugin { id, .. } => api::put_plugin_settings(id, snapshot)
                    .await
                    .map(|dto| (dto, None)),
                SettingsTarget::Theme { .. } => {
                    let edits = theme_model::edits(&baseline.get(), &snapshot);
                    api::put_theme_settings(edits, Vec::new())
                        .await
                        .map(|dto| (dto.settings, Some(dto.saved)))
                }
            };
            saving.set(false);
            // A load since the click means this form is gone: don't write its answer
            // into whatever form is showing now (a 401 still routes to login).
            if opened.get() != form_load && !matches!(result, Err(api::ApiError::Unauthorized)) {
                return;
            }
            match result {
                Ok((dto, theme_saved)) => {
                    if let Some(list) = theme_saved {
                        saved.set(list);
                    }
                    // Re-seed from the server's normalized values so the form shows the
                    // authoritative result (a clamped number, a dropped unknown key). Refs
                    // are re-seeded too (a newly-referenced media resolves its thumbnail);
                    // set refs before values so the re-mount has them.
                    baseline.set(dto.values.clone());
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

    /// Reset theme option `key` (labelled `label`, default shown as `default`) to the
    /// theme's default: send `reset: [key]` alone, then take the server's fresh values and
    /// `saved` list, keeping every other unsaved edit ([`theme_model::after_reset`]).
    /// Announces the result and moves focus to the option's line, since the button that
    /// had it is gone (or, on an error, was disabled). Shares the `saving` flag with Save,
    /// whose own guard returns while it is set, so the two never overlap.
    fn reset(self, key: String, label: String, default: String) {
        let SettingsScreen {
            values,
            refs,
            saving,
            target,
            notice,
            auth,
            baseline,
            saved,
            announce,
            opened,
            ..
        } = self;
        if saving.get() || !matches!(target.get(), SettingsTarget::Theme { .. }) {
            return;
        }
        let form_load = opened.get();
        notice.set(String::new());
        announce.set(String::new());
        saving.set(true);
        spawn_local(async move {
            let result = api::put_theme_settings(Map::new(), vec![key.clone()]).await;
            saving.set(false);
            // The owner may have left the screen (and maybe come back) while the request
            // ran: the answer belongs to the form it was pressed in, which a load replaced.
            if opened.get() != form_load && !matches!(result, Err(api::ApiError::Unauthorized)) {
                return;
            }
            match result {
                Ok(dto) => {
                    let current = values.get().map(|f| f.snapshot()).unwrap_or_default();
                    let merged = theme_model::after_reset(
                        dto.settings.values.clone(),
                        &baseline.get(),
                        &current,
                        &key,
                    );
                    baseline.set(dto.settings.values);
                    saved.set(dto.saved);
                    refs.set(dto.settings.refs);
                    values.set(Some(FormValues::new(merged)));
                    announce.set(theme_model::reset_done(&label, &default));
                    focus_field(&theme_line::line_id(&key));
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    // The notice is an alert; focus goes back to the option's line, as
                    // the button was disabled (and so dropped focus) while it ran.
                    notice.set(e);
                    focus_field(&theme_line::line_id(&key));
                }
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
        announce,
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
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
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
                        // The theme's options get their saved-or-default line and Reset;
                        // the site and plugin forms get nothing under their fields.
                        aside: if matches!(settings_target.get(), SettingsTarget::Theme { .. }) {
                            theme_line::theme_aside(screen)
                        } else {
                            FieldAside::default()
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
