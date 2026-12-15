//! The form editor's settings panel: whether the form takes submissions, what a
//! visitor sees after one (a message, or a page) and while it is closed, how long
//! submissions are kept, and the least time a person takes to fill it in. The
//! actions a submission runs are the Actions tab's (not here).

use ferropress_core::forms::{FormStatus, MIN_SECONDS_MAX, RETENTION_DAYS_RANGE};
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::{Icon, icon};
use super::FormsScreen;
use super::model::{Keep, SettingsForm};
use crate::api::{self, PageSummary};

/// The panel's id, for its toggle's `aria-controls`.
pub(super) const PANEL_ID: &str = "fp-form-settings";

/// The panel.
#[component]
pub(super) fn settings_panel(screen: FormsScreen) -> NodeHandle {
    let FormsScreen {
        panel,
        status,
        settings,
        ..
    } = screen;
    // The pages a good submission may go to, read once as the panel opens.
    let pages: Signal<Vec<PageSummary>> = Signal::new(Vec::new());
    spawn_local(async move {
        if let Ok(list) = api::list_pages().await
            && pages.is_alive()
        {
            pages.set(list);
        }
    });
    let edit = move |f: &dyn Fn(&mut SettingsForm)| settings.update(|s| f(s));
    // A post chosen through MCP is kept and shown, though only pages are offered.
    let other_link = move || {
        let current = settings.with(|s| s.redirect.clone());
        let listed = pages.with(|p| p.iter().any(|p| format!("page:{}", p.id) == current));
        (!current.is_empty() && !listed).then(|| {
            let label = format!("Go to {}", current.replace(':', " #"));
            (current, label)
        })
    };
    rsx! {
        aside {
            class: {move || if panel.get() { "panelx fmset" } else { "panelx fmset is-hidden" }},
            id: PANEL_ID,
            aria-label: "Form settings",
            div { class: "panelx__head",
                h2 { "Form settings" }
                button { class: "iconbtn panelx__close", r#type: "button", aria-label: "Close settings",
                    onclick: move || panel.set(false),
                    {icon(__scope, Icon::Close)}
                }
            }
            section { class: "sect",
                div { class: "lycard__grid",
                    label { class: "lyfield", "Status"
                        select {
                            oninput: move |v: String| status.set(if v == "closed" { FormStatus::Closed } else { FormStatus::Open }),
                            option { value: "open", selected: {move || status.get() == FormStatus::Open}, "Open: taking submissions" }
                            option { value: "closed", selected: {move || status.get() == FormStatus::Closed}, "Closed" }
                        }
                    }
                    label { class: "lyfield", "After a good submission"
                        select {
                            oninput: move |v: String| edit(&|s| s.redirect = v.clone()),
                            option { value: "", selected: {move || settings.with(|s| s.redirect.is_empty())}, "Show a message" }
                            for p in pages.get() {
                                option { key: p.id,
                                    value: format!("page:{}", p.id),
                                    selected: {
                                        let v = format!("page:{}", p.id);
                                        move || settings.with(|s| s.redirect == v)
                                    },
                                    {format!("Go to the page \u{201c}{}\u{201d}", p.title)}
                                }
                            }
                            if let Some((link, label)) = other_link() {
                                option { value: link, selected: true, {label} }
                            }
                        }
                    }
                    if settings.with(|s| s.redirect.is_empty()) {
                        label { class: "lyfield", "The message"
                            textarea { rows: "2",
                                value: {move || settings.with(|s| s.success.clone())},
                                oninput: move |v: String| edit(&|s| s.success = v.clone()),
                            }
                        }
                    }
                    label { class: "lyfield", "When closed"
                        textarea { rows: "2",
                            value: {move || settings.with(|s| s.closed.clone())},
                            oninput: move |v: String| edit(&|s| s.closed = v.clone()),
                        }
                    }
                }
            }
            section { class: "sect",
                h3 { "Submissions" }
                div { class: "lycard__grid",
                    label { class: "lyfield", "Keep them"
                        select {
                            oninput: move |v: String| {
                                let keep = Keep::ALL.into_iter().find(|k| k.label() == v).unwrap_or(Keep::Days);
                                edit(&|s| s.keep = keep);
                            },
                            for k in Keep::ALL {
                                option { key: k.label(), value: k.label(),
                                    selected: {move || settings.with(|s| s.keep == k)},
                                    {k.label()}
                                }
                            }
                        }
                        if settings.with(|s| s.keep == Keep::UntilDelivered) {
                            span { class: "lyfield__hint", "Needs an action to deliver them. Kept until each action has them, then deleted." }
                        }
                    }
                    if settings.with(|s| s.keep == Keep::Days) {
                        label { class: "lyfield", "Days"
                            input { r#type: "text", inputmode: "numeric", class: "is-size",
                                value: {move || settings.with(|s| s.days.clone())},
                                oninput: move |v: String| edit(&|s| s.days = v.clone()),
                            }
                            span { class: "lyfield__hint",
                                {format!("{} to {}.", RETENTION_DAYS_RANGE.start(), RETENTION_DAYS_RANGE.end())}
                            }
                        }
                    }
                    label { class: "lyfield", "Least time to fill it in (seconds)"
                        input { r#type: "text", inputmode: "numeric", class: "is-size",
                            value: {move || settings.with(|s| s.min_seconds.clone())},
                            oninput: move |v: String| edit(&|s| s.min_seconds = v.clone()),
                        }
                        span { class: "lyfield__hint",
                            {format!("0 to {MIN_SECONDS_MAX}. A submission sent faster is marked suspect: people take a moment, scripts don\u{2019}t.")}
                        }
                    }
                }
            }
        }
    }
}
