//! "Connect Claude to your site": three tabs (Claude's connector, Claude Desktop's config
//! file, Claude Code), each with what to copy. Shown in the one-time panel with the new
//! token filled in, and under "How to connect Claude" later, with a placeholder where the
//! token goes. The text it builds is in [`super::connect`].

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::copy_text;
use super::connect;

/// Which way in is on show.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Connector,
    Desktop,
    Code,
}

/// Which of the guide's Copy buttons last copied (or failed to).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Copied {
    None,
    Done(Item),
    Failed(Item),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Url,
    Config,
    Command,
}

/// This admin's own origin: the server it is on is the one that serves `/mcp`.
fn page_origin() -> String {
    web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default()
}

fn selected(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

/// A tab's inline style: hidden unless it is the one on show.
fn shown(on: bool) -> &'static str {
    if on { "" } else { "display:none" }
}

/// One way's tab. Switching tabs clears a copy result, which belonged to the last tab.
#[component]
fn way_tab(
    way: Signal<Way>,
    copied: Signal<Copied>,
    this: Way,
    label: &'static str,
    sub: &'static str,
) -> NodeHandle {
    rsx! {
        button {
            class: "cc__tab", role: "tab",
            aria-selected: {move || selected(way.get() == this)},
            onclick: move || {
                way.set(this);
                copied.set(Copied::None);
            },
            {label}
            small { {sub} }
        }
    }
}

/// A Copy button for `text`, saying "Copied" once it has been.
#[component]
fn copy_button(copied: Signal<Copied>, item: Item, text: Memo<String>) -> NodeHandle {
    let copy = move || {
        let text = text.get();
        spawn_local(async move {
            let ok = copy_text(&text).await;
            if copied.is_alive() {
                copied.set(if ok {
                    Copied::Done(item)
                } else {
                    Copied::Failed(item)
                });
            }
        });
    };
    rsx! {
        button {
            class: "btn btn--ghost",
            onclick: copy,
            {move || match copied.get() {
                Copied::Done(i) if i == item => "Copied",
                _ => "Copy",
            }}
        }
    }
}

/// The guide. `token` is the new token while its panel is up, else the placeholder.
#[component]
pub(super) fn connect_guide(token: Memo<String>) -> NodeHandle {
    let origin = page_origin();
    let url = connect::mcp_url(&origin);
    let name = connect::server_name(&origin);
    let reach = connect::reach(&origin);
    let way = Signal::new(if reach.is_ok() {
        Way::Connector
    } else {
        Way::Desktop
    });
    let copied = Signal::new(Copied::None);
    let config = {
        let (name, url) = (name.clone(), url.clone());
        Memo::new(move || connect::desktop_config(&name, &url, &token.get()))
    };
    let command = {
        let (name, url) = (name.clone(), url.clone());
        Memo::new(move || {
            connect::claude_code_command(&name, &url, &token.get()).unwrap_or_default()
        })
    };
    let url_text = {
        let url = url.clone();
        Memo::new(move || url.clone())
    };
    let warn = match reach {
        Ok(()) => None,
        Err(why) => Some(connect::unreachable_note(why, &origin)),
    };
    let tabs = vec![
        way_tab(
            __scope,
            way,
            copied,
            Way::Connector,
            "Claude app",
            "web, desktop, phone",
        ),
        way_tab(
            __scope,
            way,
            copied,
            Way::Desktop,
            "Claude Desktop",
            "config file",
        ),
        way_tab(__scope, way, copied, Way::Code, "Claude Code", "terminal"),
    ];
    let copy = copy_button(__scope, copied, Item::Url, url_text);
    let connector = connector_steps(__scope, copy, url, warn);
    let copy = copy_button(__scope, copied, Item::Config, config);
    let desktop = desktop_steps(__scope, copy, config, name);
    let copy = copy_button(__scope, copied, Item::Command, command);
    let code = code_steps(__scope, copy, command);
    let asks: Vec<NodeHandle> = connect::EXAMPLE_ASKS
        .iter()
        .map(|a| rsx! { li { {format!("\u{201C}{a}\u{201D}")} } })
        .collect();
    rsx! {
        div { class: "cc",
            div { class: "cc__tabs", role: "tablist", aria-label: "Ways to connect", {tabs} }
            div { role: "tabpanel",
                div { style: {move || shown(way.get() == Way::Connector)}, {connector} }
                div { style: {move || shown(way.get() == Way::Desktop)}, {desktop} }
                div { style: {move || shown(way.get() == Way::Code)}, {code} }
            }
            if matches!(copied.get(), Copied::Failed(_)) {
                p { class: "tok__copied tok__copied--err", role: "status",
                    "Couldn\u{2019}t copy. Select the text and copy it yourself."
                }
            }
            p { class: "cc__title", "Then try asking Claude" }
            ul { class: "cc__asks", {asks} }
        }
    }
}

/// Claude's own custom connector: one setup for the web, desktop and phone apps.
#[component]
fn connector_steps(copy: NodeHandle, url: String, warn: Option<String>) -> NodeHandle {
    let warn = warn.map(|w| rsx! { p { class: "cc__warn", role: "note", {w} } });
    rsx! {
        div {
            {warn}
            ol { class: "cc__steps",
                li { "In Claude, open " b { "Customize \u{203A} Connectors" } ", click " b { "+ Add" } ", then " b { "Add custom connector" } "." }
                li { "Paste this as the server URL, then click " b { "Continue" } ":"
                    div { class: "cc__field", code { class: "cc__code", {url} } {copy} }
                }
                li { "Under " b { "Sign-in method" } ", choose " b { "API key" } ". Paste your token, keep " b { "Send as: Authorization: Bearer" } ", and click " b { "Add" } "." }
                li { "In a chat, click " b { "+" } ", then " b { "Connectors" } ", and switch your site on." }
            }
            p { class: "cc__note",
                "Add it once and it works in Claude on the web, in the desktop app and on your phone. A free plan allows one custom connector. On a Team or Enterprise plan, don\u{2019}t give an owner your token for an organization connector: everyone who uses it would act as you. Use Claude Desktop\u{2019}s config file instead."
            }
        }
    }
}

/// Claude Desktop's config file, through the mcp-remote bridge.
#[component]
fn desktop_steps(copy: NodeHandle, config: Memo<String>, name: String) -> NodeHandle {
    rsx! {
        ol { class: "cc__steps",
            li { "Install " b { "Node.js" } " (the LTS version) from "
                a { href: "https://nodejs.org", target: "_blank", rel: "noopener", "nodejs.org" }
                ", if this computer doesn\u{2019}t have it yet."
            }
            li { "In Claude Desktop, open " b { "Settings \u{203A} Developer" } " and click " b { "Edit Config" } ". No Developer page? Open the file yourself: on a Mac it is "
                code { "~/Library/Application Support/Claude/claude_desktop_config.json" }
                ", on Windows "
                code { "%APPDATA%\\Claude\\claude_desktop_config.json" }
                "."
            }
            li { "If the file is empty or holds only " code { "{}" } ", replace it with this. If it already has "
                code { "\"mcpServers\"" } ", copy only the " code { {format!("\"{name}\"")} }
                " entry into it, with a comma between it and the entry before."
                div { class: "cc__field",
                    pre { class: "cc__code", {move || config.get()} }
                    {copy}
                }
            }
            li { "Save the file. Quit Claude completely (closing the window isn\u{2019}t enough) and open it again. Your site is then under " b { "+ \u{203A} Connectors" } "." }
        }
    }
}

/// Claude Code, in a terminal.
#[component]
fn code_steps(copy: NodeHandle, command: Memo<String>) -> NodeHandle {
    rsx! {
        ol { class: "cc__steps",
            li {
                if command.get().is_empty() {
                    "This site\u{2019}s address holds characters a terminal would misread, so there is no command to copy. Use the Claude Desktop tab instead."
                } else {
                    "Run this in a terminal:"
                }
                div { class: "cc__field",
                    style: {move || shown(!command.get().is_empty())},
                    pre { class: "cc__code", {move || command.get()} }
                    {copy}
                }
                if !command.get().is_empty() {
                    p { class: "cc__note",
                        "The command holds your token, so your terminal\u{2019}s history keeps it too. Clear that history if others use this computer."
                    }
                }
            }
            li { "Start " code { "claude" } " in any folder and ask away. Type " code { "/mcp" } " to check that your site is connected." }
        }
    }
}
