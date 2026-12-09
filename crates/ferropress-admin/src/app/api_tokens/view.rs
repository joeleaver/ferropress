//! The API-tokens section's markup: the make-a-token row, the one-time secret panel,
//! and the list with its loading, empty and error states (see the parent module for
//! the state and the writes).

use rinch::prelude::*;
use wasm_bindgen::JsValue;

use super::super::Load;
use super::super::users_model::{field_error, general_error};
use super::connect::TOKEN_PLACEHOLDER;
use super::connect_view::connect_guide;
use super::{Busy, Copied, TokensPanel, model};
use crate::api::{self, ApiTokenRow, TOKEN_NAME_FIELD};

/// An instant in full, in the viewer's locale (a tooltip); `""` when absent.
fn full_date(ms: Option<i64>) -> String {
    ms.map(|ms| {
        js_sys::Date::new(&JsValue::from_f64(ms as f64))
            .to_locale_string("default", &JsValue::UNDEFINED)
            .into()
    })
    .unwrap_or_default()
}

/// The "Your API tokens" panel. Its state is made here, so it lives exactly as long
/// as this mount of the Profile view (see the parent module).
#[component]
pub(in super::super) fn tokens_section(
    secret_at_stake: Signal<bool>,
    auth: super::super::AuthCtx,
) -> NodeHandle {
    let panel = TokensPanel::new(secret_at_stake, auth);
    panel.reload();
    let TokensPanel {
        list,
        load,
        load_error,
        name,
        busy,
        error,
        done,
        fresh,
        ..
    } = panel;
    // Only the name field's own message: an unrelated change must not rebuild the
    // input mid-word.
    let name_error = Memo::new(move || field_error(&error.get(), TOKEN_NAME_FIELD));
    let name_input = rsx! {
        TextInput {
            label: "Token name",
            placeholder: "laptop agent",
            autocomplete: "off",
            description: "Name it after the agent or machine that will use it.",
            error: {move || name_error.get()},
            value_fn: move || name.get(),
            oninput: move |v: String| name.set(v),
            onsubmit: move || panel.create(),
        }
    };
    let secret = secret_panel(__scope, panel);
    let placeholder = Memo::new(|| TOKEN_PLACEHOLDER.to_owned());
    let rows = token_rows(__scope, panel);
    rsx! {
        section { class: "panel",
            h2 { class: "panel__title", "API tokens" }
            p { class: "panel__note",
                "A token lets an AI agent or script use this site through MCP as you, with your role. Give each one its own token, so you can revoke it alone."
            }
            div { class: "setrow",
                div { class: "setrow__label", aria-hidden: "true", "New token" }
                div { class: "setrow__control",
                    div { class: "tok__make",
                        div { {name_input} }
                        button {
                            class: "btn btn--ghost",
                            disabled: {move || busy.get() != Busy::Idle || fresh.with(Option::is_some)},
                            title: {move || if fresh.with(Option::is_some) { model::CLOSE_FIRST } else { "" }},
                            onclick: move || panel.create(),
                            {move || if busy.get() == Busy::Creating { "Creating\u{2026}" } else { "Create token" }}
                        }
                    }
                }
            }
            {secret}
            // The same guide, for later: the panel above holds the one with the token.
            if fresh.with(Option::is_none) {
                details { class: "cc-later",
                    summary { "How to connect Claude" }
                    {connect_guide(__scope, placeholder)}
                }
            }
            if !done.get().is_empty() {
                div { class: "galley__state", role: "status", {move || done.get()} }
            }
            if !general_error(&error.get(), &[TOKEN_NAME_FIELD]).is_empty() {
                div { class: "galley__state err", role: "alert",
                    {move || general_error(&error.get(), &[TOKEN_NAME_FIELD])}
                }
            }
            if matches!(load.get(), Load::Loading) {
                div { class: "galley__state", "Loading your tokens\u{2026}" }
            }
            if matches!(load.get(), Load::Error) {
                div { class: "galley__state err", role: "alert", {move || load_error.get()} }
            }
            if matches!(load.get(), Load::Ready) && list.with(Vec::is_empty) {
                div { class: "tok__empty",
                    "No tokens yet. Create one to connect an AI agent or script."
                }
            }
            {rows}
        }
    }
}

/// The one-time panel holding a new token's secret, while it is up.
#[component]
fn secret_panel(panel: TokensPanel) -> NodeHandle {
    let TokensPanel { fresh, copied, .. } = panel;
    // The guide's copy of the token: dropped with the panel's (it reads `fresh`).
    let token = Memo::new(move || {
        fresh.with(|f| {
            f.as_ref()
                .map_or_else(|| TOKEN_PLACEHOLDER.to_owned(), |f| f.secret.clone())
        })
    });
    rsx! {
        div {
            if fresh.with(Option::is_some) {
                div { class: "tok__secret", role: "region", aria-label: "Your new token",
                    p { class: "tok__secret-title",
                        {move || fresh.with(|f| f.as_ref().map(|f| model::fresh_title(&f.name)).unwrap_or_default())}
                    }
                    p { class: "tok__secret-note",
                        "You won\u{2019}t see it again. If you lose it, revoke it and create another."
                    }
                    div { class: "tok__secret-line",
                        code { class: "tok__secret-value",
                            {move || fresh.with(|f| f.as_ref().map(|f| f.secret.clone()).unwrap_or_default())}
                        }
                        button {
                            id: model::COPY_BUTTON_ID,
                            class: "btn btn--primary",
                            onclick: move || panel.copy(),
                            "Copy"
                        }
                    }
                    p { class: "cc__lead", "Connect Claude to your site" }
                    {connect_guide(__scope, token)}
                    div { class: "tok__secret-foot",
                        button {
                            class: "btn btn--quiet",
                            onclick: move || panel.dismiss(),
                            {move || if copied.get() == Copied::Yes { "Done, I\u{2019}ve copied it" } else { "Close" }}
                        }
                        span {
                            class: {move || match copied.get() {
                                Copied::Failed => "tok__copied tok__copied--err",
                                _ => "tok__copied",
                            }},
                            role: "status",
                            {move || match copied.get() {
                                Copied::Not => "",
                                Copied::Yes => "Copied.",
                                Copied::Failed => "Couldn\u{2019}t copy. Select the token and copy it yourself.",
                            }}
                        }
                    }
                }
            }
        }
    }
}

/// The list: one row per token, each with its revoke (and the confirm in its place).
#[component]
fn token_rows(panel: TokensPanel) -> NodeHandle {
    let TokensPanel {
        list, confirming, ..
    } = panel;
    rsx! {
        div {
            if !list.with(Vec::is_empty) {
                table { class: "table tok__table",
                    thead {
                        tr {
                            th { "Name" }
                            th { class: "t-wide", "Created" }
                            th { class: "t-wide", "Last used" }
                            th { class: "t-actions", span { class: "sr-only", "Actions" } }
                        }
                    }
                    tbody {
                        for row in list.get() {
                            tr {
                                // Keyed by what the row shows, so a reload that brings back a
                                // changed row (a newer "Last used") redraws it.
                                key: model::row_key(row),
                                class: { let id = row.id; move || if confirming.get() == Some(id) { "tok--confirm" } else { "" } },
                                if confirming.get() == Some(row.id) {
                                    {revoke_ask(__scope, panel, row.clone())}
                                } else {
                                    {token_row(__scope, panel, row.clone())}
                                }
                            }
                        }
                    }
                }
                p { class: "tcount", {move || model::count_label(list.with(Vec::len))} }
            }
        }
    }
}

/// One token's cells: name and hint, created, last used, and its Revoke.
#[component]
fn token_row(panel: TokensPanel, row: ApiTokenRow) -> NodeHandle {
    let busy = panel.busy;
    let id = row.id;
    let cells: Vec<NodeHandle> = vec![
        rsx! {
            td {
                span { class: "tok__name", {row.name.clone()} }
                span { class: "t-slug", {row.hint.clone()} }
            }
        },
        rsx! {
            td { class: "t-wide t-date", title: full_date(row.created_at),
                {api::fmt_relative(row.created_at)}
            }
        },
        rsx! {
            td { class: "t-wide t-date", title: full_date(row.last_used_at),
                span {
                    class: if row.last_used_at.is_some() { "" } else { "tok__never" },
                    {model::last_used_label(api::fmt_relative(row.last_used_at))}
                }
            }
        },
        rsx! {
            td { class: "t-actions",
                button {
                    class: "btn btn--danger",
                    aria-label: format!("Revoke {}", row.name),
                    disabled: {move || busy.get() != Busy::Idle},
                    onclick: move || panel.ask_revoke(id),
                    "Revoke"
                }
            }
        },
    ];
    rsx! { {cells} }
}

/// The confirm a row shows in place of its cells.
#[component]
fn revoke_ask(panel: TokensPanel, row: ApiTokenRow) -> NodeHandle {
    let busy = panel.busy;
    let id = row.id;
    rsx! {
        td { colspan: "4",
            div { class: "tok__ask", role: "group", aria-label: "Confirm revoke",
                span { {model::revoke_question(&row.name)} }
                button {
                    class: "btn btn--danger",
                    disabled: {move || busy.get() != Busy::Idle},
                    onclick: move || panel.revoke(id),
                    {move || if busy.get() == Busy::Revoking(id) { "Revoking\u{2026}" } else { "Revoke token" }}
                }
                button {
                    class: "btn btn--quiet",
                    disabled: {move || busy.get() != Busy::Idle},
                    onclick: move || panel.keep(),
                    "Keep it"
                }
            }
        }
    }
}
