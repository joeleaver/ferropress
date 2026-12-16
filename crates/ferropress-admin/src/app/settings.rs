//! The Settings view (the forms drawer): the site settings, one plugin's
//! config, or the active theme's options (the Appearance screen). All three are
//! the same schema-driven form; only the endpoint differs, chosen by
//! [`SettingsTarget`].
//!
//! The theme's options also show, under each field, whether it holds the owner's saved
//! value or the theme's default, with a Reset for a saved one ([`theme_line`], its words
//! and rules in [`theme_model`]). A theme Save sends only the edited options, so one the
//! owner never touched keeps following the theme's default.
//!
//! Each loaded form is bound to the endpoint it came from ([`bound`]): a Save writes
//! that form's values there and nowhere else, and only once the screen is `Ready` for
//! the target on screen, so switching targets while a form loads can't misdirect one.
//!
//! A Save or Reset answered once its form is no longer on screen (another target was
//! opened, or the person left Settings) is not lost: it goes to the app's
//! [`Reports`], naming the target ([`outcome`]), since the form that would have shown
//! it is gone.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use serde_json::Map;
use wasm_bindgen_futures::spawn_local;

use ferropress_form_view::OnPickMedia;
use ferropress_render_form::{FormSchema, SettingRefs};

use super::reports::Reports;
use super::{AuthCtx, Load, View, api, focus_field};
use bound::{BoundForm, Endpoint, SaveRequest, can_reset, can_save, save_request};
use field_error::FieldError;

pub(super) use view::settings_view;

mod bound;
mod field_error;
mod outcome;
#[cfg(test)]
mod tests;
mod theme_line;
mod theme_model;
mod view;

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
/// The loaded schema and the [`BoundForm`] (the live `FormValues` the form writes,
/// bound to the endpoint it was loaded from) live in signals, so the view mounts
/// them and Save reads the same form back.
#[derive(Clone, Copy)]
pub(super) struct SettingsScreen {
    load: Signal<Load>,
    schema: Signal<Option<FormSchema>>,
    /// The form on screen, with the endpoint it belongs to. `None` from the moment
    /// another target is opened until its form arrives. Set only through
    /// [`bind`](SettingsScreen::bind).
    form: Signal<Option<BoundForm>>,
    saving: Signal<bool>,
    /// What the screen is showing (site, a plugin or the theme): its chrome and the
    /// load follow it. The nav reads it to mark its entry. A Save never writes to it
    /// directly: it writes to the endpoint bound into [`form`](Self::form).
    pub(super) target: Signal<SettingsTarget>,
    /// The resolved references for the form's id-valued widgets (EntityRef
    /// options + MediaPicker thumbnail URLs), set alongside the schema and
    /// values on load and save.
    refs: Signal<SettingRefs>,
    /// The host media picker handed to the form (see `app`).
    on_pick_media: Signal<OnPickMedia>,
    notice: Signal<String>,
    /// The setting a refused Save named (`field`) and the server's reason: shown under that
    /// field ([`field_error`]) until the next Save or load.
    field_error: Signal<Option<FieldError>>,
    toast: Signal<bool>,
    view: Signal<View>,
    /// Where an answer goes once its form is no longer on screen.
    reports: Reports,
    auth: AuthCtx,
    /// Theme options only: the keys the server lists as saved by the owner.
    saved: Signal<Vec<String>>,
    /// The polite live region's text: what a reset just did.
    announce: Signal<String>,
    /// Bumped by every load. A Save or Reset remembers it: if a load happened meanwhile
    /// (the owner opened another target, maybe came back), the answer belongs to a form
    /// that is gone, so it is reported ([`Reports`]) rather than written into the form
    /// on screen, and the fresh load is already the server's state.
    opened: Signal<u64>,
    /// Bumped by every field write (the form's [`OnFormChange`]): the form's values are
    /// not reactive, so whatever shows whether there is anything to save reads this to
    /// look again.
    edited: Signal<u64>,
}

impl SettingsScreen {
    /// Whether Save may run now: the target on screen has its own form, loaded, and it
    /// holds an edit. Reactive on every field write as well as on the form itself.
    fn can_save(self) -> bool {
        let _edits_so_far = self.edited.get();
        self.form
            .with(|f| can_save(self.load.get(), &self.target.get(), f.as_ref()))
    }

    /// Whether the form loaded as `form_load` is still the one on screen: no load since,
    /// and the person is still on Settings. Otherwise a Save or Reset answered for it
    /// goes to [`Reports`].
    fn on_screen(self, form_load: u64) -> bool {
        self.view.get() == View::Settings && self.opened.get() == form_load
    }

    /// Put `form` on screen (or none). [`can_save`](Self::can_save) reads it, so
    /// whether it holds unsaved edits shows at once.
    fn bind(self, form: Option<BoundForm>) {
        self.form.set(form);
    }

    pub(super) fn new(
        notice: Signal<String>,
        toast: Signal<bool>,
        view: Signal<View>,
        reports: Reports,
        auth: AuthCtx,
        on_pick_media: Signal<OnPickMedia>,
    ) -> Self {
        SettingsScreen {
            load: Signal::new(Load::Loading),
            schema: Signal::new(None),
            form: Signal::new(None),
            saving: Signal::new(false),
            target: Signal::new(SettingsTarget::Site),
            refs: Signal::new(SettingRefs::default()),
            on_pick_media,
            notice,
            field_error: Signal::new(None),
            toast,
            view,
            reports,
            auth,
            saved: Signal::new(Vec::new()),
            announce: Signal::new(String::new()),
            opened: Signal::new(0),
            edited: Signal::new(0),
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

    /// Fetch the schema + current values for `target` (site, a plugin or the theme). The
    /// form on screen is dropped at once (it belongs to the target being left), and on
    /// success the new one is bound to `target`'s endpoint. An answer that a later open
    /// overtook is dropped. A 401 routes back to login; any other failure shows the
    /// error state.
    fn fetch(self, target: SettingsTarget) {
        let SettingsScreen {
            load,
            schema,
            refs,
            auth,
            target: current,
            saved,
            announce,
            opened,
            ..
        } = self;
        opened.update(|n| *n += 1);
        let this_load = opened.get();
        self.field_error.set(None);
        load.set(Load::Loading);
        self.bind(None);
        announce.set(String::new());
        spawn_local(async move {
            let endpoint = Endpoint::of(&target);
            let result = match &target {
                SettingsTarget::Site => api::get_settings().await.map(|dto| (dto, None)),
                SettingsTarget::Plugin { id, .. } => {
                    api::get_plugin_settings(id).await.map(|dto| (dto, None))
                }
                SettingsTarget::Theme { .. } => api::get_theme_settings()
                    .await
                    .map(|dto| (dto.settings, Some((dto.label, dto.saved)))),
            };
            // Another open since this one started: its form is the one to show.
            if opened.get() != this_load && !matches!(result, Err(api::ApiError::Unauthorized)) {
                return;
            }
            match result {
                Ok((dto, theme)) => {
                    if let Some((label, list)) = theme {
                        current.set(SettingsTarget::Theme { label });
                        saved.set(list);
                    }
                    // Set refs + schema BEFORE flipping to Ready so the form mounts with
                    // its picker options in place (the mount reads all three).
                    refs.set(dto.refs);
                    schema.set(Some(dto.schema));
                    self.bind(Some(BoundForm::new(endpoint, dto.values)));
                    load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(_)) => load.set(Load::Error),
            }
        });
    }

    /// Persist the form on screen to the endpoint it was loaded from ([`save_request`]:
    /// nothing while a form loads, or if the form isn't the target's): snapshot the
    /// live `FormValues`, PUT it to the site, plugin or theme endpoint, and on success
    /// stamp the save toast and re-seed the form from the server's validated
    /// and normalized (e.g. clamped) values. A theme Save sends only the options
    /// edited since the last read ([`theme_model::edits`]), so untouched options stay
    /// at the theme's default rather than being saved as it. A 401 routes back to
    /// login; a validation error (400) surfaces its message. Answered once the form is
    /// no longer on screen, the outcome is reported instead, naming the target.
    fn save(self) {
        let SettingsScreen {
            load,
            form,
            refs,
            saving,
            target,
            schema,
            notice,
            field_error,
            toast,
            reports,
            auth,
            saved,
            announce,
            opened,
            ..
        } = self;
        if saving.get() {
            return;
        }
        let Some(SaveRequest {
            endpoint,
            values: snapshot,
            baseline,
        }) = form.with(|f| save_request(load.get(), &target.get(), f.as_ref()))
        else {
            return;
        };
        let form_load = opened.get();
        let subject = outcome::subject(&target.get());
        notice.set(String::new());
        field_error.set(None);
        announce.set(String::new());
        saving.set(true);
        spawn_local(async move {
            // `theme_saved` is the theme's `saved` list (None for the site and plugins). Only
            // the site settings name the field a refusal is about.
            let result = match &endpoint {
                Endpoint::Site => api::put_settings(snapshot).await.map(|dto| (dto, None)),
                Endpoint::Plugin(id) => api::put_plugin_settings(id, snapshot)
                    .await
                    .map(|dto| (dto, None))
                    .map_err(field_error::unattributed),
                Endpoint::Theme => {
                    let edits = theme_model::edits(&baseline, &snapshot);
                    api::put_theme_settings(edits, Vec::new())
                        .await
                        .map(|dto| (dto.settings, Some(dto.saved)))
                        .map_err(field_error::unattributed)
                }
            };
            saving.set(false);
            // The form is gone (another target opened, or Settings left): don't write
            // its answer into whatever shows now, but say how it went (a 401 still
            // routes to login).
            if !self.on_screen(form_load) {
                match result {
                    Ok(_) => reports.done(outcome::saved(&subject)),
                    Err(api::SaveError::Unauthorized) => auth.session_expired(),
                    Err(api::SaveError::Rejected(r)) => {
                        reports.failed(outcome::not_saved(&subject, &r.message))
                    }
                }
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
                    // set refs before values so the re-mount has them. The answer is
                    // bound to the endpoint it was saved to, as the form it replaces was.
                    refs.set(dto.refs);
                    self.bind(Some(BoundForm::new(endpoint, dto.values)));
                    toast.set(true);
                    TimeoutFuture::new(1600).await;
                    toast.set(false);
                }
                Err(api::SaveError::Unauthorized) => auth.session_expired(),
                Err(api::SaveError::Rejected(r)) => {
                    field_error.set(FieldError::of(&r));
                    notice.set(schema.with(|s| field_error::notice(s.as_ref(), &r)));
                }
            }
        });
    }

    /// Reset theme option `key` (labelled `label`, default shown as `default`) to the
    /// theme's default: send `reset: [key]` alone, then take the server's fresh values and
    /// `saved` list, keeping every other unsaved edit ([`theme_model::after_reset`]).
    /// Announces the result and moves focus to the option's line, since the button that
    /// had it is gone (or, on an error, was disabled). Shares the `saving` flag with Save,
    /// whose own guard returns while it is set, so the two never overlap. Answered once
    /// the form is no longer on screen, the outcome is reported instead.
    fn reset(self, key: String, label: String, default: String) {
        let SettingsScreen {
            form,
            load,
            target,
            refs,
            saving,
            notice,
            reports,
            auth,
            saved,
            announce,
            opened,
            ..
        } = self;
        // Only on the theme's own form, loaded and on screen.
        let theme_form = form.with(|f| can_reset(load.get(), &target.get(), f.as_ref()));
        if saving.get() || !theme_form {
            return;
        }
        let form_load = opened.get();
        let subject = outcome::subject(&target.get());
        notice.set(String::new());
        announce.set(String::new());
        saving.set(true);
        spawn_local(async move {
            let result = api::put_theme_settings(Map::new(), vec![key.clone()]).await;
            saving.set(false);
            // The owner may have left the screen (and maybe come back) while the request
            // ran: the answer belongs to the form it was pressed in, which is gone. Say
            // how it went instead.
            if !self.on_screen(form_load) {
                match result {
                    Ok(_) => reports.done(outcome::reset(&subject, &label)),
                    Err(api::ApiError::Unauthorized) => auth.session_expired(),
                    Err(api::ApiError::Message(e)) => {
                        reports.failed(outcome::not_reset(&subject, &label, &e))
                    }
                }
                return;
            }
            match result {
                Ok(dto) => {
                    let (current, baseline) = form
                        .with(|f| {
                            f.as_ref()
                                .map(|f| (f.values.snapshot(), f.baseline.clone()))
                        })
                        .unwrap_or_default();
                    let merged = theme_model::after_reset(
                        dto.settings.values.clone(),
                        &baseline,
                        &current,
                        &key,
                    );
                    saved.set(dto.saved);
                    refs.set(dto.settings.refs);
                    self.bind(Some(BoundForm::with_edits(
                        Endpoint::Theme,
                        dto.settings.values,
                        merged,
                    )));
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
