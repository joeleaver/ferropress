//! Deleting and restoring a store-owned theme (surface sections 6.1 and 7.1, P3).
//!
//! Delete is offered only on a store-owned theme the site doesn't use: a file
//! theme's folder is the theme, so only removing the folder removes it, and the
//! built-in can't go. The confirm
//! names every theme forked from it, which keep working (each holds its own copy). A
//! deleted theme keeps its revisions, draft and options, and its id stays reserved;
//! "Deleted themes" under the list restores it whole.
//!
//! Design: `docs/design/mockups/theme-editing/themes.html` (states "Delete a theme"
//! and "Restored").

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::route::ThemeRoute;
use super::shared::{Ctx, arm_dialog, plate};
use crate::api;
use crate::api::themes::{self as themes_api, DeletedTheme, Descendant, ThemeSummary};

/// Whether the list offers Delete on the theme's row: a store-owned theme the site
/// isn't using. The server refuses the rest, each with its reason.
pub(super) fn deletable(theme: &ThemeSummary) -> bool {
    theme.store_owned() && !theme.active
}

/// The confirm's first paragraph: what a delete does, and what it keeps.
fn confirm_lead(head: Option<u64>) -> String {
    let kept = match head {
        Some(1) => "Its 1 revision is kept".to_owned(),
        Some(n) => format!("Its {n} revisions are kept"),
        None => "Everything it holds is kept".to_owned(),
    };
    format!(
        "It leaves the theme list and stops serving. {kept}, and you can restore it from Deleted themes."
    )
}

/// The heading over the forks the confirm names.
fn forks_heading(count: usize) -> String {
    if count == 1 {
        "1 theme was forked from it. It keeps working.".to_owned()
    } else {
        format!("{count} themes were forked from it. They keep working.")
    }
}

/// The note beside a fork's name: its id, and for a fork of a fork, which one.
fn fork_note(d: &Descendant, all: &[Descendant]) -> String {
    if d.depth <= 1 {
        return d.theme.clone();
    }
    let parent = all
        .iter()
        .find(|p| p.theme == d.forked_from_theme)
        .map(|p| label(&p.name, &p.theme))
        .unwrap_or_else(|| d.forked_from_theme.clone());
    format!("{}, a fork of {parent}", d.theme)
}

/// A theme as a person names it: its label, else its id.
fn label(name: &str, id: &str) -> String {
    if name.is_empty() {
        id.to_owned()
    } else {
        name.to_owned()
    }
}

/// A deleted theme's line: when, and by whom (with the token, over MCP).
fn deleted_line(theme: &DeletedTheme, when: &str) -> String {
    let token = theme
        .via_token
        .as_ref()
        .and_then(|t| t.name.clone())
        .filter(|t| !t.is_empty());
    match (&theme.deleted_by, token) {
        (Some(who), Some(token)) => format!("Deleted {when} by {who} via {token}"),
        (Some(who), None) => format!("Deleted {when} by {who}"),
        (None, _) => format!("Deleted {when}"),
    }
}

/// The forks the confirm names, read from the theme's lineage.
#[derive(Clone, Debug, PartialEq)]
enum Forks {
    Loading,
    Known(Vec<Descendant>),
    /// The lineage didn't load; the delete still works, and forks keep working.
    Unknown,
}

/// The open confirm.
#[derive(Clone, Debug, PartialEq)]
struct DeleteDialog {
    theme: String,
    name: String,
    head: Option<u64>,
    forks: Forks,
    error: String,
    busy: bool,
}

/// Delete and restore: the confirm, the deleted themes, and the last restore. All
/// signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct DeleteState {
    dialog: Signal<Option<DeleteDialog>>,
    deleted: Signal<Vec<DeletedTheme>>,
    /// The theme a restore is running for.
    restoring: Signal<Option<String>>,
    /// The theme restored last, for the slip over the list.
    restored: Signal<Option<DeletedTheme>>,
    /// A refused restore's message, over the deleted themes.
    notice: Signal<String>,
    ctx: Ctx,
}

impl DeleteState {
    pub(super) fn new(ctx: Ctx) -> Self {
        DeleteState {
            dialog: Signal::new(None),
            deleted: Signal::new(Vec::new()),
            restoring: Signal::new(None),
            restored: Signal::new(None),
            notice: Signal::new(String::new()),
            ctx,
        }
    }

    /// Clear what an earlier visit left: the slip and a refusal.
    pub(super) fn reset(self) {
        self.restored.set(None);
        self.notice.set(String::new());
    }

    /// Close the confirm (a move to another screen, or a reload, does too).
    pub(super) fn close(self) {
        self.dialog.set(None);
    }

    /// Read the deleted themes. One that doesn't load leaves the section out; the
    /// list stays usable.
    pub(super) fn load(self, generation: u64) {
        self.restoring.set(None);
        spawn_local(async move {
            let result = themes_api::deleted_themes().await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(themes) => self.deleted.set(themes),
                Err(e) => {
                    self.deleted.set(Vec::new());
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice
                            .set(format!("The deleted themes didn\u{2019}t load: {message}"));
                    }
                }
            }
        });
    }

    /// Open the confirm for `theme`, then read what was forked from it.
    pub(super) fn open(self, theme: String, name: String, head: Option<u64>) {
        self.dialog.set(Some(DeleteDialog {
            theme: theme.clone(),
            name,
            head,
            forks: Forks::Loading,
            error: String::new(),
            busy: false,
        }));
        let generation = self.ctx.now();
        spawn_local(async move {
            let forks = match themes_api::lineage(&theme).await {
                // A fork already deleted isn't one that keeps working.
                Ok(lineage) => Forks::Known(
                    lineage
                        .descendants
                        .into_iter()
                        .filter(|d| !d.deleted)
                        .collect(),
                ),
                Err(_) => Forks::Unknown,
            };
            if !self.ctx.current(generation) {
                return;
            }
            self.dialog.update(|d| {
                if let Some(d) = d.as_mut().filter(|d| d.theme == theme) {
                    d.forks = forks;
                }
            });
        });
    }

    /// Delete the theme in the confirm; `on_done` reloads the list.
    fn send(self, on_done: Callback) {
        let Some(dialog) = self.dialog.get() else {
            return;
        };
        if dialog.busy {
            return;
        }
        self.dialog.update(|d| {
            if let Some(d) = d {
                d.busy = true;
                d.error.clear();
            }
        });
        self.restored.set(None);
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = themes_api::delete_theme(&dialog.theme).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(()) => {
                    self.dialog.set(None);
                    on_done.invoke();
                }
                Err(e) => {
                    let message = self.ctx.failed(&e);
                    self.dialog.update(|d| {
                        if let Some(d) = d {
                            d.busy = false;
                            if let Some(message) = message {
                                d.error = message;
                            }
                        }
                    });
                }
            }
        });
    }

    /// Restore a deleted theme; `on_done` reloads the list.
    fn restore(self, theme: DeletedTheme, on_done: Callback) {
        if self.restoring.get().is_some() {
            return;
        }
        self.restoring.set(Some(theme.id.clone()));
        self.notice.set(String::new());
        self.restored.set(None);
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = themes_api::restore_theme(&theme.id).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.restoring.set(None);
            match result {
                Ok(()) => {
                    self.restored.set(Some(theme));
                    on_done.invoke();
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                }
            }
        });
    }
}

/// The slip over the list once a theme is restored.
#[component]
pub(super) fn restored_slip(state: DeleteState) -> NodeHandle {
    let restored = state.restored;
    rsx! {
        div {
            if let Some(theme) = restored.get() {
                div { class: "slip slip--ok", role: "status",
                    div { class: "slip__body",
                        strong { {format!("Restored {}", label(&theme.name, &theme.id))} }
                        p { {format!("It serves revision {} again, under its own id. It isn\u{2019}t active until you activate it.", theme.live_revision)} }
                    }
                }
            }
        }
    }
}

/// "Deleted themes", under the list: each with its history and Restore.
#[component]
pub(super) fn deleted_section(state: DeleteState, on_done: Callback) -> NodeHandle {
    let DeleteState {
        deleted, notice, ..
    } = state;
    rsx! {
        div {
            if !deleted.get().is_empty() || !notice.get().is_empty() {
                section { class: "deleted", aria-labelledby: "te-dl-title",
                    h2 { class: "deleted__title", id: "te-dl-title", "Deleted themes" }
                    p { class: "deleted__sub",
                        "Each keeps its revisions. Restore brings it back as it was; its id stays reserved until then."
                    }
                    if !notice.get().is_empty() {
                        div { class: "errorbox", role: "alert",
                            strong { "That didn\u{2019}t work." }
                            p { {move || notice.get()} }
                        }
                    }
                    div { class: "themes", role: "list",
                        for theme in deleted.get() {
                            div { key: theme.id.clone(), class: "trow trow--deleted", role: "listitem",
                                {deleted_row(__scope, state, theme.clone(), on_done.clone())}
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One deleted theme's row: History opens its history read only (nothing there
/// writes), and Restore brings the theme back with all of it.
#[component]
fn deleted_row(state: DeleteState, theme: DeletedTheme, on_done: Callback) -> NodeHandle {
    let restoring = state.restoring;
    let ctx = state.ctx;
    let history_id = theme.id.clone();
    let line = deleted_line(&theme, &api::fmt_relative(Some(theme.deleted_at)));
    let busy_id = theme.id.clone();
    let busy = Memo::new(move || restoring.get().as_deref() == Some(busy_id.as_str()));
    let restore_theme = theme.clone();
    rsx! {
        div { class: "trow__cols",
            div {
                div { class: "trow__name", {label(&theme.name, &theme.id)} }
                span { class: "trow__id", {theme.id.clone()} }
            }
            div { class: "trow__meta",
                span { class: "tag tag--store", "Store-owned" }
                span { class: "muted", {line} }
            }
            div { class: "trow__meta",
                span { class: "trow__rev",
                    {plate(__scope, theme.live_revision, "plate plate--sm")}
                    " live when deleted"
                }
            }
            div { class: "trow__actions",
                button { class: "btn btn--ghost btn--sm", r#type: "button",
                    title: "Read its revisions; nothing there changes it",
                    onclick: move || ctx.go(ThemeRoute::History(history_id.clone())),
                    "History"
                }
                button { class: "btn btn--ghost btn--sm", r#type: "button",
                    disabled: {move || restoring.get().is_some()},
                    onclick: move || state.restore(restore_theme.clone(), on_done.clone()),
                    {move || if busy.get() { "Restoring\u{2026}" } else { "Restore" }}
                }
            }
        }
    }
}

/// The confirm, while one is open.
#[component]
pub(super) fn delete_dialog(state: DeleteState, on_done: Callback) -> NodeHandle {
    let dialog = state.dialog;
    // Only opening and closing rebuild it; the forks and a refusal update it in place.
    let open = Memo::new(move || dialog.with(Option::is_some));
    rsx! {
        div {
            if open.get() {
                div { class: "scrim",
                    {dialog_body(__scope, state, on_done.clone())}
                }
            }
        }
    }
}

/// The forks the confirm names; nothing when none was forked from it.
#[component]
fn forks_box(list: Vec<Descendant>) -> NodeHandle {
    if list.is_empty() {
        return rsx! { div {} };
    }
    let items: Vec<NodeHandle> = list
        .iter()
        .map(|d| {
            rsx! {
                li {
                    {label(&d.name, &d.theme)}
                    " "
                    span { class: "muted", {format!("\u{00B7} {}", fork_note(d, &list))} }
                }
            }
        })
        .collect();
    rsx! {
        div { class: "delconfirm__forks",
            strong { {forks_heading(list.len())} }
            ul { {items} }
            p { "Their history still names it, marked deleted." }
        }
    }
}

/// The confirm itself.
#[component]
fn dialog_body(state: DeleteState, on_done: Callback) -> NodeHandle {
    let dialog = state.dialog;
    let Some(fixed) = dialog.get() else {
        return rsx! { div {} };
    };
    let forks = Memo::new(move || {
        dialog.with(|d| {
            d.as_ref()
                .map(|d| d.forks.clone())
                .unwrap_or(Forks::Unknown)
        })
    });
    let busy = Memo::new(move || dialog.with(|d| d.as_ref().is_some_and(|d| d.busy)));
    let error =
        Memo::new(move || dialog.with(|d| d.as_ref().map(|d| d.error.clone()).unwrap_or_default()));
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-dl-confirm",
            style: "width:min(34rem,100%)",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-dl-confirm",
                    {format!("Delete {}?", label(&fixed.name, &fixed.theme))}
                }
            }
            div { class: "dialog__body",
                p { class: "delconfirm__lead", {confirm_lead(fixed.head)} }
                match forks.get() {
                    Forks::Loading => p { class: "small muted", role: "status", "Looking for themes forked from it\u{2026}" },
                    Forks::Unknown => p { class: "small muted", "Any theme forked from it keeps working: each holds its own copy." },
                    Forks::Known(list) => div { {forks_box(__scope, list)} },
                }
                if !error.get().is_empty() {
                    div { class: "errorbox", role: "alert",
                        strong { "The theme wasn\u{2019}t deleted." }
                        p { {move || error.get()} }
                    }
                }
            }
            div { class: "dialog__foot",
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: move || state.close(),
                    "Cancel"
                }
                button { class: "btn btn--danger-solid", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.send(on_done.clone()),
                    {move || if busy.get() { "Deleting\u{2026}" } else { "Delete theme" }}
                }
            }
        }
    };
    arm_dialog(__scope, &root, move || state.close());
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The delete confirm (#186): Escape cancels it wherever the focus is, its
    /// dialog traps Tab, and closing gives the focus back to what opened it.
    #[test]
    fn escape_cancels_the_delete_confirm_and_returns_the_focus() {
        use rinch_core::events::dispatch_dismiss;

        use super::super::test_dom::{Screen, ctx};

        let state = DeleteState::new(ctx());
        let s = Screen::mount(|scope| delete_dialog(scope, state, Callback::new(|| {})));
        assert!(!dispatch_dismiss(), "closed: Escape is not the confirm's");

        s.opener.focus();
        // As `open` sets it, without the lineage read it starts.
        state.dialog.set(Some(DeleteDialog {
            theme: "bold".into(),
            name: "Bold".into(),
            head: Some(3),
            forks: Forks::Unknown,
            error: String::new(),
            busy: false,
        }));
        let dialog = s.dialog().expect("the open confirm");
        assert!(dialog.get_attribute("data-trap-focus").is_some());
        s.lose_focus();

        assert!(dispatch_dismiss(), "the open confirm consumes Escape");
        assert!(state.dialog.with(Option::is_none), "Escape cancelled it");
        assert!(s.dialog().is_none(), "and unmounted it");
        assert_eq!(
            s.focused(),
            Some(s.opener.node_id()),
            "the opener has the focus"
        );
    }
    use crate::api::themes::TokenRef;

    #[test]
    fn delete_is_offered_only_on_a_store_owned_theme_the_site_does_not_use() {
        let store = ThemeSummary {
            kind: "store".into(),
            ..ThemeSummary::default()
        };
        assert!(deletable(&store));
        let active = ThemeSummary {
            active: true,
            ..store.clone()
        };
        assert!(!deletable(&active));
        for kind in ["files", "built_in"] {
            let other = ThemeSummary {
                kind: kind.into(),
                ..ThemeSummary::default()
            };
            assert!(!deletable(&other), "{kind}");
        }
    }

    #[test]
    fn the_confirm_says_what_is_kept_and_names_the_forks() {
        assert_eq!(
            confirm_lead(Some(3)),
            "It leaves the theme list and stops serving. Its 3 revisions are kept, and you can restore it from Deleted themes."
        );
        assert!(confirm_lead(Some(1)).contains("Its 1 revision is kept"));
        assert_eq!(
            forks_heading(1),
            "1 theme was forked from it. It keeps working."
        );
        assert_eq!(
            forks_heading(2),
            "2 themes were forked from it. They keep working."
        );
        let night = Descendant {
            theme: "night".into(),
            name: "Night".into(),
            depth: 1,
            ..Descendant::default()
        };
        let variant = Descendant {
            theme: "variant".into(),
            forked_from_theme: "night".into(),
            depth: 2,
            ..Descendant::default()
        };
        let all = [night.clone(), variant.clone()];
        assert_eq!(fork_note(&night, &all), "night");
        assert_eq!(fork_note(&variant, &all), "variant, a fork of Night");
    }

    #[test]
    fn a_deleted_theme_says_when_and_by_whom() {
        let mut theme = DeletedTheme {
            id: "dark".into(),
            deleted_by: Some("jane".into()),
            ..DeletedTheme::default()
        };
        assert_eq!(deleted_line(&theme, "2h ago"), "Deleted 2h ago by jane");
        theme.via_token = Some(TokenRef {
            name: Some("laptop".into()),
            ..TokenRef::default()
        });
        assert_eq!(
            deleted_line(&theme, "2h ago"),
            "Deleted 2h ago by jane via laptop"
        );
        theme.deleted_by = None;
        assert_eq!(deleted_line(&theme, "2h ago"), "Deleted 2h ago");
    }
}
