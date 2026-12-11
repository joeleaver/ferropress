//! The nav-menu screens: the Menus cabinet (`View::Menus`, theme locations and the list
//! of menus) and the menu editor (`View::MenuEditor`, one menu's item tree and the
//! add-item picker).
//!
//! Design: `design/menus-mockup.html`; styles: `styles/menus.rs`. This module holds the
//! shared state ([`MenuCtx`] and the row types); [`cabinet`] and [`editor`] the two
//! screens; [`rows`] one item row; [`picker`] the add-item modal; [`tree`] the pure
//! flat-with-depth tree operations and the conversion to and from the API's forest.

mod cabinet;
mod editor;
mod new_menu;
mod outcome;
mod picker;
mod rows;
#[cfg(test)]
mod tests;
mod tree;

use std::collections::HashMap;

use rinch::prelude::*;
use rinch::{Owner, current_owner, unowned};

use super::reports::Reports;
use super::{AuthCtx, Load, View, api};

pub(super) use cabinet::{menus_view, open_menus};
pub(super) use editor::{menu_editor_may_leave, menu_editor_view};

/// The deepest a menu item may nest (ancestor count). Mirrors the server's
/// `MAX_MENU_DEPTH = ferropress_serve::MAX_NAV_DEPTH - 1` (a serve const the wasm crate
/// can't import) — so the "indent" affordance greys out at exactly the depth the server
/// would reject. The server re-validates authoritatively; this is a UX guard only. Keep
/// in lockstep with that const (a menu deeper than the theme's recursion cap 500s the site).
const MAX_MENU_DEPTH: u32 = 5;

/// A menu's own settings, as the editor shows them or as the server last answered them.
#[derive(Clone, Debug, Default, PartialEq)]
struct MenuMeta {
    name: String,
    slug: String,
    auto_add: bool,
}

impl MenuMeta {
    /// What saving `edited` over `self` (the last answered state) changes: only the
    /// fields that differ, so a save doesn't write back a loaded value over a change
    /// made elsewhere since.
    fn changes(&self, edited: &MenuMeta) -> api::MenuChanges {
        api::MenuChanges {
            name: (edited.name != self.name).then(|| edited.name.clone()),
            slug: (edited.slug != self.slug).then(|| edited.slug.clone()),
            auto_add_pages: (edited.auto_add != self.auto_add).then_some(edited.auto_add),
        }
    }
}

/// What a menu row points at. The id-based kinds carry their target id; a `Custom`
/// item's URL lives in its editable per-row signal (not here), so the target is
/// reconstructed at save time. Kind never changes without remove+re-add (WP-faithful),
/// so it is a static per-row fact — reordering only moves the row, never its kind.
#[derive(Clone, Debug, PartialEq, Default)]
enum RowKind {
    Post(u64),
    Page(u64),
    Term(u64),
    // `#[default]` only to satisfy the rinch `#[component]` macro (MenuRowView takes a
    // `RowKind` prop, whose generated default props need `RowKind: Default`).
    #[default]
    Custom,
}

/// The add-item picker's tab (S4: replaces a bare `u8`, whose `_ => Custom` wildcard
/// silently rendered the Custom form for any unrecognized value — an exhaustive match
/// makes that class of bug a compile error instead). `Categories`/`Tags` both browse
/// `LinkCandidates::terms` (split by `LinkCandidate::taxonomy`, per the pinned
/// two-taxonomy vocabulary); `Custom` has no server-side candidates at all.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PickerTab {
    #[default]
    Pages,
    Posts,
    Categories,
    Tags,
    Custom,
}

impl PickerTab {
    /// The Custom-link tab is the ONE tab with no candidate list at all — its own
    /// URL/label form instead of a search box + rows.
    fn is_custom(self) -> bool {
        matches!(self, PickerTab::Custom)
    }

    /// Every OTHER tab is a server-searched candidate list (the search box shows,
    /// and typing into it re-queries via the SAME `reload_candidates` all four
    /// share — never a client-side re-filter).
    fn is_searchable(self) -> bool {
        !self.is_custom()
    }
}

/// One tree row's STRUCTURE (the flat-with-depth model). The tree is a pre-order
/// sequence held in `Signal<Vec<MenuRow>>`; a row's PARENT is implicit — the nearest
/// preceding row at `depth - 1`. Only structural ops (reorder / add / remove) mutate
/// this Vec; label/URL/new-tab edits go to the per-row [`RowEdit`] signals so a keystroke
/// never re-fires the whole tree. `resolved` is the static server display sidecar.
#[derive(Clone)]
struct MenuRow {
    /// Stable within the edit session — the `for` key. Loaded items reuse the server id
    /// string; new items get `"n{k}"` (disjoint from the numeric server ids).
    cid: String,
    /// `Some` = an existing item (its id round-trips on save); `None` = a new item.
    server_id: Option<u64>,
    depth: u32,
    kind: RowKind,
    /// The server-resolved display (title + optional href) for a Post/Page/Term target;
    /// `None` for a `Custom` item (its URL is the target).
    resolved: Option<api::ResolvedTarget>,
}

/// `PartialEq` deliberately EXCLUDES `depth`: the keyed tree `for` re-runs a surviving
/// row's view (and tears down its DOM, dropping focus) only when its data compares
/// unequal. An indent/outdent changes ONLY `depth` — and that is rendered by the row's
/// reactive `class:`/`style:` closures reading the live tree, NOT by a rebuild. Excluding
/// `depth` here keeps a nest/un-nest a pure in-place attribute update: focus on the just-
/// pressed Indent/Outdent button survives, and the reactive closures do their job. (A
/// reorder — move up/down — changes order, not per-row data, so it already only moves nodes.)
impl PartialEq for MenuRow {
    fn eq(&self, other: &Self) -> bool {
        self.cid == other.cid
            && self.server_id == other.server_id
            && self.kind == other.kind
            && self.resolved == other.resolved
    }
}

/// A row's EDITABLE state, one dedicated `Signal` per field (the SchemaForm/FieldRow
/// discipline). Held in a cid-keyed map OUTSIDE the tree Vec so a keystroke touches only
/// its own input node — never the collection signal that drives the tree `for`. `Copy`
/// (all fields are `Signal`), so it threads through row closures freely.
#[derive(Clone, Copy)]
struct RowEdit {
    label: Signal<String>,
    /// Used only by a `Custom` row (the editable URL).
    url: Signal<String>,
    new_tab: Signal<bool>,
}

/// The nav-menu editing signals, bundled into one `Copy` context (the `AuthCtx`
/// discipline) so the two views + the many helpers thread them without 20-arg
/// signatures. Shared app signals (`view`/`notice`/`toast`/`auth`) ride along too.
#[derive(Clone, Copy)]
pub(super) struct MenuCtx {
    // Menus list + location panel.
    list: Signal<Vec<api::MenuSummary>>,
    list_state: Signal<Load>,
    locations: Signal<Vec<api::MenuLocationRow>>,
    // The open menu editor.
    edit_id: Signal<Option<u64>>,
    name: Signal<String>,
    slug: Signal<String>,
    /// WordPress's "automatically add new top-level pages" flag for the open menu. Seeded from
    /// the load/save response (the single source), toggled by the editor, persisted on Save.
    auto_add: Signal<bool>,
    /// The name, slug and auto-add flag as the server last answered them, so a save
    /// sends only what the person changed ([`MenuMeta::changes`]).
    base: Signal<MenuMeta>,
    /// The menu's revision the open tree was loaded (or last saved) at, sent back with
    /// every items save so one over a change made elsewhere is refused.
    rev: Signal<i64>,
    /// A save was refused because the menu changed elsewhere since `rev`. The editor
    /// keeps the person's edits on screen and offers a reload (which discards them).
    stale: Signal<bool>,
    /// The tree STRUCTURE (drives the `for`); reorder/add/remove only.
    tree: Signal<Vec<MenuRow>>,
    /// cid -> per-row edit signals (label / URL / new-tab).
    edits: Signal<HashMap<String, RowEdit>>,
    /// Monotonic source of new-item cids (`"n{k}"`).
    next_cid: Signal<u64>,
    load: Signal<Load>,
    saving: Signal<bool>,
    /// Set on any structural or field edit; cleared on a successful save/reload. Gates
    /// the unsaved-changes confirm on every exit path (+ the `beforeunload` guard).
    pub(super) dirty: Signal<bool>,
    /// One menu-editor visit (`open_menu_editor` bumps it). A load, save or
    /// delete that resolves touches the editor, or navigates, only if that
    /// same visit is still showing ([`MenuCtx::on_visit`]): the nav lets the
    /// user leave while one is in flight, and may come back to another menu.
    visit: Signal<u64>,
    /// Drag-and-drop reorder/nest (rinch's pointer-synthesized element DnD). `drag` carries the
    /// dragged row's cid (its whole subtree moves); `drop_hint` is the hovered zone's key
    /// (`"gap:{cid}"` | `"into:{cid}"` | `"end"` | `""`) for the reactive drop-target highlight.
    drag: DragContext<String>,
    drop_hint: Signal<String>,
    // The add-item picker.
    picker_open: Signal<bool>,
    candidates: Signal<api::LinkCandidates>,
    candidates_state: Signal<Load>,
    /// Monotonic request generation for the search — a stale (out-of-order) response is
    /// dropped so a slow earlier query can't overwrite a newer one (the `editor_session`
    /// discipline).
    candidates_gen: Signal<u64>,
    picker_query: Signal<String>,
    picker_tab: Signal<PickerTab>,
    /// The candidates checked for a BULK add (accumulates across searches within a tab; cleared on
    /// open/close/tab-switch so a Pages selection can't leak into Posts). "Add N selected" commits
    /// them all at once (dedup-guarded against items already in the tree).
    picker_selected: Signal<Vec<api::LinkCandidate>>,
    custom_url: Signal<String>,
    custom_label: Signal<String>,
    picker_err: Signal<String>,
    // Shared app signals.
    pub(super) view: Signal<View>,
    notice: Signal<String>,
    toast: Signal<bool>,
    /// Where a save's or delete's answer goes once its editor visit is over.
    reports: Reports,
    auth: AuthCtx,
    /// The owner the menu state was created under (`None` = app lifetime). Per-row
    /// [`RowEdit`] signals are stored in `edits`, so they must live exactly as long as
    /// this state — see [`MenuCtx::in_state_owner`].
    owner: Signal<Option<Owner>>,
}

impl MenuCtx {
    /// Fresh menu-editor state, sharing the app's `view`/`notice`/`toast`/`auth`.
    /// Everything is created under the CURRENT owner, which [`Self::in_state_owner`]
    /// later reuses for per-row signals.
    /// Start a new menu-editor visit; returns its generation.
    fn begin_visit(self) -> u64 {
        self.visit.update(|g| *g += 1);
        self.visit.get()
    }

    /// Whether menu-editor visit `visit` is still the one showing.
    fn on_visit(self, visit: u64) -> bool {
        self.view.get() == View::MenuEditor && self.visit.get() == visit
    }

    pub(super) fn new(
        view: Signal<View>,
        notice: Signal<String>,
        toast: Signal<bool>,
        reports: Reports,
        auth: AuthCtx,
    ) -> Self {
        Self {
            list: Signal::new(Vec::<api::MenuSummary>::new()),
            list_state: Signal::new(Load::Loading),
            locations: Signal::new(Vec::<api::MenuLocationRow>::new()),
            edit_id: Signal::new(Option::<u64>::None),
            visit: Signal::new(0u64),
            name: Signal::new(String::new()),
            slug: Signal::new(String::new()),
            auto_add: Signal::new(false),
            base: Signal::new(MenuMeta::default()),
            rev: Signal::new(0i64),
            stale: Signal::new(false),
            tree: Signal::new(Vec::<MenuRow>::new()),
            edits: Signal::new(HashMap::<String, RowEdit>::new()),
            next_cid: Signal::new(0u64),
            load: Signal::new(Load::Loading),
            saving: Signal::new(false),
            dirty: Signal::new(false),
            drag: DragContext::new(),
            drop_hint: Signal::new(String::new()),
            picker_open: Signal::new(false),
            candidates: Signal::new(api::LinkCandidates::default()),
            candidates_state: Signal::new(Load::Loading),
            candidates_gen: Signal::new(0u64),
            picker_query: Signal::new(String::new()),
            picker_tab: Signal::new(PickerTab::default()),
            picker_selected: Signal::new(Vec::<api::LinkCandidate>::new()),
            custom_url: Signal::new(String::new()),
            custom_label: Signal::new(String::new()),
            picker_err: Signal::new(String::new()),
            view,
            notice,
            toast,
            reports,
            auth,
            owner: Signal::new(current_owner()),
        }
    }

    /// Run `f` under the owner of the menu state, so signals it creates (a row's
    /// [`RowEdit`]) live as long as `edits`, which holds them. Since rinch#3027 a handler
    /// runs under the owner of the code that wrote it: "Add to menu" lives in the picker
    /// modal's `if` branch, so signals created there were freed the moment the picker
    /// closed, and the next read of the new row's label panicked.
    fn in_state_owner<R>(self, f: impl FnOnce() -> R) -> R {
        match self.owner.with(Clone::clone) {
            Some(owner) => owner.run(f),
            None => unowned(f),
        }
    }
}

/// The minimal signal bundle the Locations panel's `<select>` rows need: the menu list (the
/// options), the current assignments (the source of truth reloaded after an assign), a notice
/// sink, and the auth bundle for a 401. Passing THIS (4 signals) to `MenuLocationView` instead of
/// the whole 26-signal `MenuCtx` shrinks the throwaway signals the `#[component]`
/// `..Default::default()` allocates per render — rinch never frees signals (F6).
#[derive(Clone, Copy)]
struct LocCtx {
    list: Signal<Vec<api::MenuSummary>>,
    locations: Signal<Vec<api::MenuLocationRow>>,
    notice: Signal<String>,
    auth: AuthCtx,
}

impl Default for LocCtx {
    fn default() -> Self {
        LocCtx {
            list: Signal::new(Vec::new()),
            locations: Signal::new(Vec::new()),
            notice: Signal::new(String::new()),
            auth: AuthCtx::default(),
        }
    }
}
