//! The Plugins view (the cabinet): the installed plugins, each opening its
//! config in the Settings view when it has one.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::settings::SettingsScreen;
use super::{AuthCtx, Load, View, api};

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct PluginsScreen {
    list: Signal<Vec<api::PluginDescriptor>>,
    state: Signal<Load>,
    /// Where a configurable plugin's row opens its config.
    settings: SettingsScreen,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl PluginsScreen {
    pub(super) fn new(
        settings: SettingsScreen,
        notice: Signal<String>,
        view: Signal<View>,
        auth: AuthCtx,
    ) -> Self {
        PluginsScreen {
            list: Signal::new(Vec::new()),
            state: Signal::new(Load::Loading),
            settings,
            notice,
            view,
            auth,
        }
    }

    /// Switch to the Plugins view and (re)load the installed-plugin list.
    pub(super) fn open(self) {
        self.notice.set(String::new());
        self.view.set(View::Plugins);
        self.fetch();
    }

    /// Fetch the installed-plugin list, tracking `state`. A 401 routes back
    /// to login; any other failure shows the error state.
    fn fetch(self) {
        let PluginsScreen {
            list, state, auth, ..
        } = self;
        state.set(Load::Loading);
        spawn_local(async move {
            match api::list_plugins().await {
                Ok(v) => {
                    list.set(v);
                    state.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(_)) => state.set(Load::Error),
            }
        });
    }
}

/// A plugin-cabinet row's presentation fields, precomputed so the reactive `for`
/// body reads each once. `hint` is the trailing affordance (configurable vs not).
#[derive(Clone, PartialEq)]
struct PluginRowVm {
    id: String,
    name: String,
    has_settings: bool,
    hint: &'static str,
}

fn plugin_row_vms(list: &[api::PluginDescriptor]) -> Vec<PluginRowVm> {
    list.iter()
        .map(|p| PluginRowVm {
            id: p.id.clone(),
            name: p.name.clone(),
            has_settings: p.has_settings,
            hint: if p.has_settings {
                "Configure \u{2192}"
            } else {
                "No settings"
            },
        })
        .collect()
}

/// The Plugins view: one row per installed plugin.
#[component]
pub(super) fn plugins_view(screen: PluginsScreen) -> NodeHandle {
    let PluginsScreen {
        list: plugins_list,
        state: plugins_state,
        settings,
        notice,
        ..
    } = screen;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Plugins" }
                    span { class: "masthead__spacer" }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title", "Plugins" }
                    span { class: "galley__count",
                        {move || match plugins_state.get() {
                            Load::Ready => format!("{} installed", plugins_list.get().len()),
                            _ => String::new(),
                        }}
                    }
                }
                if !notice.get().is_empty() {
                    div { class: "galley__state err", {move || notice.get()} }
                }
                if matches!(plugins_state.get(), Load::Loading) {
                    div { class: "galley__state", "Opening the cabinet\u{2026}" }
                }
                if matches!(plugins_state.get(), Load::Error) {
                    div { class: "galley__state err", "Plugins are unavailable right now." }
                }
                for row in plugin_row_vms(&plugins_list.get()) {
                    button {
                        key: row.id.clone(),
                        class: "row",
                        onclick: {
                            let id = row.id.clone();
                            let name = row.name.clone();
                            let configurable = row.has_settings;
                            move || {
                                if configurable {
                                    settings.open_plugin(id.clone(), name.clone());
                                } else {
                                    notice.set(
                                        "This plugin has no configurable settings.".to_owned(),
                                    );
                                }
                            }
                        },
                        span { class: "row__mark", "\u{2295}" }
                        span {
                            span { class: "row__title", {row.name} }
                            span { class: "row__slug", {row.id} }
                        }
                        span { class: "row__edit", {row.hint} }
                    }
                }
                if matches!(plugins_state.get(), Load::Ready) && plugins_list.get().is_empty() {
                    div { class: "galley__state", "No plugins installed." }
                }
            }
        }
    }
}
