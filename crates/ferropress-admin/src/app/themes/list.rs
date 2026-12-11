//! The theme list (`#themes`): one row per theme with its kind, whether it is
//! customized, its base status, its live revision with when and by whom, a draft
//! marker, what this server serves when it is not the live revision with its
//! fallback ([`super::server_status`]), and the notes this server's own files
//! call for. A banner leads to the
//! conflicts screen for each theme a deploy is waiting on. Every theme with a
//! live revision, and the built-in, can be forked into a new theme, a theme can
//! be imported from a zip here ([`super::import`]), and a store-owned theme the
//! site doesn't use can be deleted and later restored ([`super::delete`]).
//!
//! Design: `docs/design/mockups/theme-editing/themes.html` and `fork.html`. The
//! rules are in [`super::list_model`].

use std::collections::HashMap;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::delete::{self, DeleteState, delete_dialog, deleted_section, restored_slip};
use super::fork::{ForkFrom, ForkState, fork_dialog};
use super::import::{ImportState, import_button, import_slip};
use super::list_model::{self as model, Customized, Note};
use super::route::ThemeRoute;
use super::server_status::{self, ServerNote};
use super::shared::{Ctx, error_box, plate, skeleton_rows};
use crate::api;
use crate::api::themes::{self as themes_api, At, RebaseDraft, Rev, ThemeSummary};

/// The list's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ListState {
    themes: Signal<Vec<ThemeSummary>>,
    load: Signal<Load>,
    error: Signal<String>,
    /// Each theme's live revision, read after the list (its date and author).
    lives: Signal<HashMap<String, Rev>>,
    /// How many files differ from its files, per customized file theme.
    differing: Signal<HashMap<String, usize>>,
    /// The theme a rebase onto this server's files is running for.
    rebasing: Signal<Option<String>>,
    /// A refused action's message, over the list.
    notice: Signal<String>,
    fork: ForkState,
    /// An import from a zip, and its slip.
    import: ImportState,
    /// The delete confirm, the deleted themes and a restore.
    delete: DeleteState,
    ctx: Ctx,
}

impl ListState {
    pub(super) fn new(ctx: Ctx) -> Self {
        ListState {
            themes: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            error: Signal::new(String::new()),
            lives: Signal::new(HashMap::new()),
            differing: Signal::new(HashMap::new()),
            rebasing: Signal::new(None),
            notice: Signal::new(String::new()),
            fork: ForkState::new(ctx),
            import: ImportState::new(ctx),
            delete: DeleteState::new(ctx),
            ctx,
        }
    }

    /// Open the list: clear what an earlier visit left on it, and read it fresh.
    pub(super) fn open(self) {
        self.notice.set(String::new());
        self.import.reset();
        self.delete.reset();
        self.reload();
    }

    /// Read the list fresh, then each theme's live revision and changed files.
    fn reload(self) {
        self.load.set(Load::Loading);
        self.rebasing.set(None);
        self.fork.close();
        self.delete.close();
        let generation = self.ctx.now();
        self.delete.load(generation);
        spawn_local(async move {
            let result = themes_api::list_themes().await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(list) => {
                    self.themes.set(list.clone());
                    self.load.set(Load::Ready);
                    self.read_details(generation, list);
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.error.set(message);
                        self.load.set(Load::Error);
                    }
                }
            }
        });
    }

    /// The live revisions and changed-file counts the rows show. A detail that
    /// doesn't load leaves its row without it; the row stays usable.
    fn read_details(self, generation: u64, list: Vec<ThemeSummary>) {
        for theme in list {
            if let Some(live) = theme.live_revision {
                let id = theme.id.clone();
                spawn_local(async move {
                    if let Ok(detail) = themes_api::get_revision(&id, live).await
                        && self.ctx.current(generation)
                    {
                        self.lives.update(|m| {
                            m.insert(id, detail.rev);
                        });
                    }
                });
            }
            if model::is_file_theme(&theme) && theme.customized {
                let id = theme.id.clone();
                spawn_local(async move {
                    if let Ok(diff) = themes_api::diff(&id, At::Base, At::Live).await
                        && self.ctx.current(generation)
                    {
                        self.differing.update(|m| {
                            m.insert(id, diff.files.len());
                        });
                    }
                });
            }
        }
    }

    /// Rebase the theme's draft onto this server's (older) files. Nothing goes
    /// live: the draft opens, on the conflicts screen if any file conflicts.
    fn rebase_onto_these_files(self, id: String, onto: String) {
        if self.rebasing.get().is_some() {
            return;
        }
        self.rebasing.set(Some(id.clone()));
        self.notice.set(String::new());
        let generation = self.ctx.now();
        spawn_local(async move {
            let body = RebaseDraft {
                onto_disk_base: Some(onto),
                onto_live: false,
            };
            let result = themes_api::rebase(&id, &body).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.rebasing.set(None);
            match result {
                Ok(rebased) if rebased.conflicts.is_empty() => self.ctx.go(ThemeRoute::Edit(id)),
                Ok(_) => self.ctx.go(ThemeRoute::Conflicts(id)),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                }
            }
        });
    }
}

/// The theme list screen.
#[component]
pub(super) fn list_view(state: ListState) -> NodeHandle {
    let ListState {
        themes,
        load,
        error,
        notice,
        import,
        ctx,
        ..
    } = state;
    let on_imported = Callback::new(move || state.reload());
    let on_restored = Callback::new(move || state.reload());
    let on_deleted = Callback::new(move || state.reload());
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here",
                        button { class: "masthead__crumb", r#type: "button",
                            onclick: move || ctx.open_appearance(),
                            "Appearance"
                        }
                        span { class: "masthead__slash", aria-hidden: "true", " / " }
                        b { "Theme editor" }
                    }
                    span { class: "masthead__spacer" }
                    button { class: "btn btn--quiet", r#type: "button",
                        onclick: move || ctx.open_appearance(),
                        "Theme options"
                    }
                    {import_button(__scope, import, on_imported)}
                }
            }
            div { class: "wrap",
                p { class: "te-lede",
                    "Edit a theme\u{2019}s files here or over MCP. Every publish is a numbered revision you can go back to."
                }
                {import_slip(__scope, import)}
                {restored_slip(__scope, state.delete)}
                if !notice.get().is_empty() {
                    div { class: "errorbox", role: "alert",
                        strong { "That didn\u{2019}t work." }
                        p { {move || notice.get()} }
                    }
                }
                match load.get() {
                    Load::Loading => {skeleton_rows(__scope, "trow", "Loading themes")},
                    Load::Error => {error_box(__scope, "The themes didn\u{2019}t load.", error, Callback::new(move || state.open()))},
                    Load::Ready => div {
                        for theme in themes.get().into_iter().filter(|t| t.pending_rebase.is_some()) {
                            {waiting_banner(__scope, ctx, theme)}
                        }
                        div { class: "themes", role: "list",
                            {list_head(__scope)}
                            for theme in themes.get() {
                                div { key: theme.id.clone(), class: "trow", role: "listitem",
                                    {theme_row(__scope, state, theme.clone())}
                                }
                            }
                        }
                        if themes.get().iter().all(|t| t.kind == "built_in") {
                            div { class: "empty",
                                h3 { "No editable themes yet" }
                                p {
                                    "A built-in theme comes with Ferropress, so it can\u{2019}t be edited in place. Fork it to edit a copy here, or add a theme folder under "
                                    code { "--themes-dir" }
                                    " and restart, and it shows here, editable."
                                }
                            }
                        }
                        {deleted_section(__scope, state.delete, on_restored.clone())}
                    },
                }
            }
            {fork_dialog(__scope, state.fork)}
            {delete_dialog(__scope, state.delete, on_deleted)}
        }
    }
}

/// The column headings over the rows (hidden from assistive tech: each row
/// reads whole, as a list item).
#[component]
pub(super) fn list_head() -> NodeHandle {
    rsx! {
        div { class: "trow trow--head", aria-hidden: "true",
            span { "Theme" }
            span { "Source" }
            span { "Live revision" }
            span {}
        }
    }
}

/// The banner for a theme a deploy is waiting on.
#[component]
fn waiting_banner(ctx: Ctx, theme: ThemeSummary) -> NodeHandle {
    let text = model::waiting_banner(&theme).unwrap_or_default();
    let serving = match theme.live_revision {
        Some(n) => format!(
            "The site keeps serving revision {n} until someone resolves them. Nothing is lost."
        ),
        None => "Nothing goes live until someone resolves them. Nothing is lost.".to_owned(),
    };
    let id = theme.id.clone();
    rsx! {
        div { class: "banner banner--conflict", role: "status",
            div { class: "banner__body",
                strong { {text} }
                p { {serving} }
            }
            button { class: "btn btn--primary btn--sm", r#type: "button",
                onclick: move || ctx.go(ThemeRoute::Conflicts(id.clone())),
                "Resolve conflicts"
            }
        }
    }
}

/// One theme's row: name and id, kind and customized, live revision and
/// stamps, actions, then its notes.
#[component]
fn theme_row(state: ListState, theme: ThemeSummary) -> NodeHandle {
    let ListState {
        lives,
        differing,
        rebasing,
        fork,
        delete: deleter,
        ctx,
        ..
    } = state;
    let (kind_label, kind_class, kind_small) = model::kind_tag(&theme);
    let name = if theme.name.is_empty() {
        theme.id.clone()
    } else {
        theme.name.clone()
    };
    let id = theme.id.clone();
    let stamps: Vec<NodeHandle> = model::stamps(&theme)
        .into_iter()
        .map(|s| rsx! { span { class: s.class, title: s.title.clone(), {s.text.clone()} } })
        .collect();
    let notes: Vec<NodeHandle> = model::notes(&theme)
        .into_iter()
        .map(|note| theme_note(__scope, theme.id.clone(), note, state))
        .collect();
    let server_note =
        server_status::server_note(&theme).map(|note| server_note_view(__scope, note));
    let unusable = model::files_unusable(&theme);
    let built_in = theme.kind == "built_in";
    let exportable = model::exportable(&theme);
    let deletable = delete::deletable(&theme);
    let (delete_id, delete_name, head) = (id.clone(), name.clone(), theme.head);
    let live = theme.live_revision;
    let customized_theme = theme.clone();
    let line = Memo::new(move || {
        model::customized_line(
            &customized_theme,
            differing.with(|m| m.get(&customized_theme.id).copied()),
        )
    });
    let rev_id = id.clone();
    // What a fork from the list copies: the built-in, or the live revision.
    let fork_from = if built_in {
        Some(ForkFrom::BuiltIn)
    } else {
        live.map(ForkFrom::Live)
    };
    let (fork_id, fork_name) = (id.clone(), name.clone());
    let (edit_id, history_id, export_id, modified_id) =
        (id.clone(), id.clone(), id.clone(), id.clone());
    rsx! {
        div { class: "trow__cols",
            div {
                div { class: "trow__name",
                    {name}
                    if theme.active {
                        span { class: "stamp stamp--live", "Active" }
                    }
                }
                span { class: "trow__id", {id.clone()} }
            }
            div { class: "trow__meta",
                span { class: kind_class, {kind_label} " " small { {kind_small} } }
                match line.get() {
                    Customized::Muted(_) => span { class: "muted", {move || line_text(line.get())} },
                    Customized::Link(_) => button { class: "linkbtn", r#type: "button",
                        onclick: { let target = modified_id.clone(); move || ctx.go(ThemeRoute::Modified(target.clone())) },
                        {move || line_text(line.get())}
                    },
                }
            }
            div { class: "trow__meta",
                match live {
                    Some(n) => span { class: "trow__rev",
                        button { class: "linkbtn", r#type: "button", title: "History",
                            onclick: { let h = rev_id.clone(); move || ctx.go(ThemeRoute::History(h.clone())) },
                            {plate(__scope, n, "plate plate--sm")}
                        }
                        " "
                        {move || lives.with(|m| m.get(&rev_id).map(|r| model::rev_line(r, &api::fmt_relative(Some(r.created_at)))).unwrap_or_default())}
                    },
                    None => span { class: "trow__rev", "No revisions" },
                }
                {stamps}
            }
            div { class: "trow__actions",
                if !unusable {
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::Edit(edit_id.clone())),
                        {if built_in { "View files" } else { "Edit" }}
                    }
                }
                if live.is_some() {
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::History(history_id.clone())),
                        "History"
                    }
                }
                if exportable {
                    button { class: "btn btn--quiet btn--sm", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::Export(export_id.clone())),
                        "Export"
                    }
                }
                if let Some(from) = fork_from.clone() {
                    button { class: if built_in { "btn btn--ghost btn--sm" } else { "btn btn--quiet btn--sm" }, r#type: "button",
                        title: "Copy it into a new theme kept in this site\u{2019}s store",
                        onclick: move || fork.open(fork_id.clone(), fork_name.clone(), from.clone()),
                        "Fork"
                    }
                }
                if deletable {
                    button { class: "btn btn--danger btn--sm", r#type: "button",
                        title: "Delete it; its history is kept and it can be restored",
                        onclick: move || deleter.open(delete_id.clone(), delete_name.clone(), head),
                        "Delete"
                    }
                }
            }
            {server_note}
            {notes}
            if rebasing.get().as_deref() == Some(id.as_str()) {
                p { class: "trow__note", role: "status",
                    span { class: "spinner", aria-hidden: "true" }
                    " Bringing these files into the draft\u{2026}"
                }
            }
        }
    }
}

/// One note under a row.
#[component]
fn theme_note(theme_id: String, note: Note, state: ListState) -> NodeHandle {
    let text = model::note_text(&theme_id, &note);
    match note {
        Note::Failed { .. } => rsx! { p { class: "trow__note trow__note--warn", {text} } },
        Note::OlderFiles { this_server, .. } => {
            let id = theme_id.clone();
            rsx! {
                p { class: "trow__note",
                    {text}
                    " "
                    button { class: "linkbtn", r#type: "button",
                        onclick: move || state.rebase_onto_these_files(id.clone(), this_server.clone()),
                        "Rebase onto these files"
                    }
                    " (into the draft; nothing goes live until you publish)."
                }
            }
        }
        Note::Missing { .. } => rsx! { p { class: "trow__note", {text} } },
        Note::FailsToLoad { error, .. } => rsx! {
            div { class: "trow__group",
                p { class: "trow__note", {text} }
                if let Some(e) = error.clone() {
                    div { class: "cmd trow__err", {e} }
                }
            }
        },
    }
}

/// What this server serves, when it is not the live revision with its fallback:
/// the sentence, then the server's own words.
#[component]
fn server_note_view(note: ServerNote) -> NodeHandle {
    let class = if note.warn {
        "trow__note trow__note--warn"
    } else {
        "trow__note"
    };
    rsx! {
        div { class: "trow__group",
            p { class: class, {note.text.clone()} }
            div { class: "cmd trow__err", {note.detail.clone()} }
        }
    }
}

/// The customized line's words, whichever way it shows.
fn line_text(line: Customized) -> String {
    match line {
        Customized::Muted(text) | Customized::Link(text) => text,
    }
}
