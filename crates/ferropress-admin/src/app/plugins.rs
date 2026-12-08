//! The Plugins view: the installed plugins in a table, each opening its config in
//! the Settings view when it has one.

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

/// The Plugins view: one table row per installed plugin; a plugin with settings
/// opens its config (the Settings view), one without says so and offers nothing.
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
                if !notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
                }
                if matches!(plugins_state.get(), Load::Loading) {
                    div { class: "galley__state", "Loading\u{2026}" }
                }
                if matches!(plugins_state.get(), Load::Error) {
                    div { class: "galley__state err", "Plugins are unavailable right now." }
                }
                if matches!(plugins_state.get(), Load::Ready) && plugins_list.get().is_empty() {
                    div { class: "galley__state", "No plugins installed." }
                }
                if matches!(plugins_state.get(), Load::Ready) && !plugins_list.get().is_empty() {
                    p { class: "t-count", {move || installed_label(plugins_list.with(Vec::len))} }
                    table { class: "table",
                        thead {
                            tr {
                                th { "Plugin" }
                                th { "Settings" }
                                th { class: "t-actions", span { class: "sr-only", "Actions" } }
                            }
                        }
                        tbody {
                            for plugin in plugins_list.get() {
                                tr { key: plugin.id.clone(),
                                    {plugin_cells(__scope, settings, plugin.clone())}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One plugin's cells: its name (opening its settings when it has any) and id,
/// whether it has settings, and Configure.
#[component]
fn plugin_cells(settings: SettingsScreen, plugin: api::PluginDescriptor) -> NodeHandle {
    let open = {
        let (id, name) = (plugin.id.clone(), plugin.name.clone());
        move || settings.open_plugin(id.clone(), name.clone())
    };
    let title = if plugin.has_settings {
        let open = open.clone();
        rsx! { button { class: "t-title", onclick: open, {plugin.name.clone()} } }
    } else {
        rsx! { span { class: "t-title", {plugin.name.clone()} } }
    };
    let action = plugin.has_settings.then(|| {
        rsx! {
            div { class: "t-row-actions",
                button {
                    class: "btn btn--quiet",
                    aria-label: format!("Configure {}", plugin.name),
                    onclick: open,
                    "Configure"
                }
            }
        }
    });
    let cells: Vec<NodeHandle> = vec![
        rsx! { td { {title} span { class: "t-slug", {plugin.id.clone()} } } },
        rsx! { td { class: "t-meta", {if plugin.has_settings { "Configurable" } else { "None" }} } },
        rsx! { td { class: "t-actions", {action} } },
    ];
    rsx! { {cells} }
}

/// "1 plugin installed" / "N plugins installed".
fn installed_label(n: usize) -> String {
    if n == 1 {
        "1 plugin installed".to_owned()
    } else {
        format!("{n} plugins installed")
    }
}

#[cfg(test)]
mod tests {
    use super::installed_label;

    #[test]
    fn the_count_line_agrees_with_its_number() {
        assert_eq!(installed_label(0), "0 plugins installed");
        assert_eq!(installed_label(1), "1 plugin installed");
        assert_eq!(installed_label(3), "3 plugins installed");
    }
}
