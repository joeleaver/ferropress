//! The admin SPA: one whole-page rinch app driven by a `Signal<View>` (login → content
//! list → editor, plus Settings/Plugins) and a `Signal<EntityKind>` axis that shares the
//! list + editor between flat Posts and hierarchical Pages (nested `/parent/child`
//! permalinks + a parent/menu_order/template). Ported from the letterpress "composing
//! room" mockup (`design/mockup.html`).
//!
//! The rich-text editor is rinch's `Editor` (re-exported by `rinch-web`); content
//! crosses the wire as Ferropress `BlockTree` JSON and is converted to/from the
//! editor's `DocNode` by `ferropress-editor-bridge`. The `EditorHandle` lives in a
//! `Signal` (which is `Copy`) so every nested reactive closure can obtain a clone
//! with `.get()` — no ownership threading.

use std::collections::{HashMap, HashSet};

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use rinch::{Owner, current_owner, unowned};
use rinch_web::{Editor, EditorHandle, TabBehavior, create_editor};
use wasm_bindgen_futures::spawn_local;

use ferropress_editor_bridge as bridge;
use ferropress_form_view::{FormValues, MediaChosen, OnFormChange, OnPickMedia, SchemaForm};
use ferropress_render_form::{FormSchema, SettingRefs};

use crate::api::{self, LinkTarget, PostSummary, UserDto};

mod comments;
mod editor_fields;
mod editor_send;
mod image_insert;
mod link_popover;
mod login;
mod media_browse;
mod media_library;
mod media_picker;
mod media_upload;
mod meta_fields;
mod nav;
mod nav_bar;
mod new_menu;
mod page_editor;
mod post_editor;
mod profile;
mod publish_date;
mod select_options;
mod taxonomy;
mod term_form;
mod terms_list;
mod toolbar;
mod users;
mod users_model;
mod users_view;
mod widgets;

use comments::{CommentsScreen, comments_view};
use editor_fields::{EditorField, Invalid};
use login::login_plate;
use media_library::{MediaScreen, media_view};
use media_picker::{Chosen, Picker, featured_choice, media_picker};
use meta_fields::{featured_field, page_meta_fields, slug_field, status_field};
use nav_bar::{NavCtx, admin_nav};
use new_menu::new_menu_button;
use page_editor::{PageMeta, new_page, open_page, preview_page, save_page};
use post_editor::{new_post, open_post, preview_post, save_post};
use profile::{ProfileScreen, profile_view};
use publish_date::{PublishDate, publish_date_field, save_label_now};
use taxonomy::{
    StagedOrAssigned, StagedTag, TaxonomyPanel, TermsCtx, VocabLoad, before_leaving_editor,
    commit_buffers_for_save, fetch_hierarchical_trees, invalidate_vocab, load_vocab,
    mark_rejected_staged_tag, missing_term_id, multiple_cap_message, reseed_terms, seed_terms,
    singularize,
};
use term_form::{TERM_SLUG_FIELD_ID, term_fields};
use terms_list::{TERMS_HEADING_ID, load_term_list, open_terms_view, taxonomy_label, terms_list};
use toolbar::editor_toolbar;
use users::UsersScreen;
use users_view::users_view;
use widgets::{WidgetsScreen, widgets_view};

/// Which of the three views is showing. `Boot` is the transient initial state while
/// the session cookie is checked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    Boot,
    Login,
    List,
    Editor,
    Settings,
    Plugins,
    /// The nav-menu "cabinet": the menus list + the theme-location assignment panel.
    Menus,
    /// Editing ONE menu's item tree (the reorderable forest + the add-item picker).
    MenuEditor,
    /// The taxonomy "cabinet": a taxonomy switcher + the active taxonomy's flat-with-
    /// depth term list (mirrors `View::Menus`).
    Terms,
    /// Creating or editing ONE term (Name/Slug/Description/Parent/Delete).
    TermEditor,
    /// The media library: browse, upload, alt text, delete (`media_library`).
    Media,
    /// The theme's widget areas: add, remove, reorder, edit (`widgets`, Editor+).
    Widgets,
    /// Comment moderation: the pending/approved/spam/trash queues (`comments`, Editor+).
    Comments,
    /// The accounts list and one account's editor (`users`, Administrator-only).
    Users,
    /// Your own display name and password (`profile`, every role).
    Profile,
}

/// Which content type the shared List + Editor views are working on. Posts are flat
/// (slug-addressed); Pages are hierarchical (nested `/parent/child` permalinks, a
/// `parent`/`menu_order`/`template`). The two share the same editor machinery (the
/// rinch editor, title/slug/status/featured signals, the toolbar); Pages just add the
/// hierarchy meta controls and hit the `/admin/api/pages` endpoints. A `Signal<EntityKind>`
/// (Copy) selects which — every List/Editor branch and dispatch reads it.
#[derive(Clone, Copy, PartialEq)]
enum EntityKind {
    Post,
    Page,
}

/// Load state of a fetched list.
#[derive(Clone, Copy, PartialEq)]
enum Load {
    Loading,
    Ready,
    Error,
}

/// What the shared settings form is editing: the first-party site settings, or a
/// specific plugin's config. The `Settings` view + its load/save switch on this, so
/// one FormSchemaRenderer serves both surfaces (the plugin config is a pure addition
/// — no new form-rendering code).
#[derive(Clone, PartialEq)]
enum SettingsTarget {
    Site,
    Plugin { id: String, name: String },
}

/// The signals a guarded request needs to route back to login on a 401. `Signal` is
/// `Copy`, so this bundle is `Copy` too and threads through the async closures freely.
#[derive(Clone, Copy)]
struct AuthCtx {
    view: Signal<View>,
    me_user: Signal<Option<UserDto>>,
    login_error: Signal<String>,
    /// SF17: the SAME signal handles `TermsCtx::taxonomies`/`hierarchical_terms`
    /// hold — cleared on session end so a re-login always re-fetches (never a
    /// stale vocabulary from a prior session). Not the WHOLE `TermsCtx` (a
    /// circular type — `TermsCtx` itself carries an `AuthCtx`), just the two
    /// fields this needs.
    vocab_taxonomies: Signal<Vec<api::TaxonomyDto>>,
    vocab_hierarchical_terms: Signal<HashMap<String, Vec<api::TermDto>>>,
    /// `TermsCtx::vocab_load`/`vocab_gen`: reset alongside the two above, or
    /// `load_vocab`'s `Ready` guard would keep serving the emptied vocabulary
    /// to the next session (and the nav would lose its taxonomy entries).
    vocab_load: Signal<VocabLoad>,
    vocab_gen: Signal<u64>,
    /// The site time zone publish dates are shown and chosen in (from the session,
    /// refreshed by every loaded or saved entry); see [`publish_date`].
    site_timezone: Signal<String>,
}

impl AuthCtx {
    /// A guarded endpoint returned 401 (expired / revoked session): forget the user,
    /// explain on the login screen, and route there — never a false "outage".
    fn session_expired(self) {
        self.me_user.set(None);
        self.login_error
            .set("Your session ended \u{2014} please sign in again.".to_owned());
        self.view.set(View::Login);
        self.clear_vocab();
    }

    /// SF17: drop the shared taxonomy vocabulary — shared by `session_expired`
    /// (an implicit 401) and the explicit "Sign out" click, the two session-end
    /// paths. `load_vocab`'s own idempotency guard (`taxonomies.is_empty()`) is
    /// what makes this take effect: the NEXT sign-in's first post/posts-list
    /// visit re-fetches for real instead of silently reusing whatever the PRIOR
    /// session last saw.
    fn clear_vocab(self) {
        self.vocab_taxonomies.set(Vec::new());
        self.vocab_hierarchical_terms.set(HashMap::new());
        // Not fetched any more, and a fetch still in flight from the ended
        // session must not land in the next one.
        self.vocab_load.set(VocabLoad::default());
        self.vocab_gen.update(|g| *g += 1);
    }
}

/// The deepest a menu item may nest (ancestor count). Mirrors the server's
/// `MAX_MENU_DEPTH = ferropress_serve::MAX_NAV_DEPTH - 1` (a serve const the wasm crate
/// can't import) — so the "indent" affordance greys out at exactly the depth the server
/// would reject. The server re-validates authoritatively; this is a UX guard only. Keep
/// in lockstep with that const (a menu deeper than the theme's recursion cap 500s the site).
const MAX_MENU_DEPTH: u32 = 5;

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
struct MenuCtx {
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
    dirty: Signal<bool>,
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
    view: Signal<View>,
    notice: Signal<String>,
    toast: Signal<bool>,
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

    fn new(view: Signal<View>, notice: Signal<String>, toast: Signal<bool>, auth: AuthCtx) -> Self {
        Self {
            list: Signal::new(Vec::<api::MenuSummary>::new()),
            list_state: Signal::new(Load::Loading),
            locations: Signal::new(Vec::<api::MenuLocationRow>::new()),
            edit_id: Signal::new(Option::<u64>::None),
            visit: Signal::new(0u64),
            name: Signal::new(String::new()),
            slug: Signal::new(String::new()),
            auto_add: Signal::new(false),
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

// The `Default` impls below exist ONLY to satisfy the rinch `#[component]` macro: it builds a
// component's props via `{ ..Default::default() }` (fully evaluated even when every field is
// overridden), so every prop TYPE must impl `Default`. `MenuLocationView` takes a `LocCtx` prop
// (which carries an `AuthCtx`), so both need it. Manual impls because `Signal<T>` has no `Default`
// (`#[derive(Default)]` can't be used); the default values are throwaway placeholders. `MenuCtx`
// itself is NOT a component prop (the row component `MenuRowView` takes discrete signals, and the
// location component takes `LocCtx`), so it needs no `Default` — F6.
impl Default for AuthCtx {
    fn default() -> Self {
        AuthCtx {
            view: Signal::new(View::Boot),
            me_user: Signal::new(None),
            login_error: Signal::new(String::new()),
            vocab_taxonomies: Signal::new(Vec::new()),
            vocab_hierarchical_terms: Signal::new(HashMap::new()),
            vocab_load: Signal::new(VocabLoad::default()),
            vocab_gen: Signal::new(0),
            site_timezone: Signal::new(String::new()),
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

/// `View::Terms` (the taxonomy management list + switcher) and `View::TermEditor`
/// (the create/edit form) — a separate bundle from `TermsCtx` (which is the post
/// editor's OWN vocabulary + assignment state): this is the taxonomy MANAGEMENT
/// surface, with its own list (fetched WITH counts — `TermsCtx::hierarchical_terms`
/// is deliberately the `?counts=0` cheap mode the post editor's checklist needs, a
/// different request), its own create/edit form fields, and its own dirty/save
/// state (SF16). `terms: TermsCtx` rides along only so a term
/// create/update/delete can invalidate the shared vocabulary the post editor reads
/// (`invalidate_vocab`) — this view never touches `terms`'s OWN assignment fields.
#[derive(Clone, Copy)]
struct TermsViewCtx {
    // View::Terms — the switcher + list.
    /// The active taxonomy's KEY (which tab is showing). Never a raw index: the
    /// server-sorted taxonomy list is the source of truth, and a key survives a
    /// vocabulary reload that a positional index wouldn't.
    active_taxonomy: Signal<String>,
    list: Signal<Vec<api::TermDto>>,
    list_state: Signal<Load>,
    /// C5's fix: a monotonic generation for `load_term_list` — the
    /// `candidates_gen`/`vocab_gen` idiom. Without it, two term-list fetches
    /// (a fast tab switch firing request B before request A resolves) can be
    /// in flight together, and whichever RESOLVES LAST wins regardless of
    /// which taxonomy tab is actually active by then — silently mislabeling
    /// `tv.list` under the WRONG heading.
    term_list_gen: Signal<u64>,

    // View::TermEditor — the create/edit form. `edit_id: None` = create.
    edit_id: Signal<Option<u64>>,
    /// The taxonomy this term belongs to (fixed for the life of one editor visit —
    /// a term never moves taxonomies). Also determines the Parent field's presence
    /// (flat taxonomies have none).
    edit_taxonomy: Signal<String>,
    edit_name: Signal<String>,
    /// SF11: `None` on CREATE (empty field, "auto from name" placeholder, NOT
    /// controlled — matches the post/page slug idiom); `Some(current slug)` on
    /// EDIT (pre-filled, controlled — an edit's empty slug means "keep the
    /// current one" server-side, so the UI must show what that current one IS,
    /// never silently re-derive from a changed name).
    edit_slug: Signal<String>,
    edit_description: Signal<String>,
    edit_parent: Signal<Option<u64>>,
    /// SF12: `meta._rev` as loaded/last-saved, snapshotted and echoed back as
    /// `expected_rev` — the server 409s a stale save rather than silently
    /// reverting a rename/re-parent that happened elsewhere.
    edit_rev: Signal<i64>,
    saving: Signal<bool>,
    /// SF16: sibling to the menu editor's own `dirty`/beforeunload guard.
    dirty: Signal<bool>,
    /// One term-editor visit (both openers bump it). A save or delete that
    /// resolves touches the form, or navigates, only if that same visit is
    /// still showing ([`TermsViewCtx::on_visit`]) — see `MenuCtx::visit`.
    visit: Signal<u64>,

    terms: TermsCtx,
    view: Signal<View>,
    notice: Signal<String>,
    toast: Signal<bool>,
    auth: AuthCtx,
}

impl TermsViewCtx {
    /// Start a new term-editor visit; returns its generation.
    fn begin_visit(self) -> u64 {
        self.visit.update(|g| *g += 1);
        self.visit.get()
    }

    /// Whether term-editor visit `visit` is still the one showing.
    fn on_visit(self, visit: u64) -> bool {
        self.view.get() == View::TermEditor && self.visit.get() == visit
    }
}

/// The editor's per-document signals, shared by posts and pages, bundled so the
/// open/new/save/preview functions take ONE parameter instead of a dozen loose
/// ones (B5). `terms` (the taxonomy half) rides along so every post seed/save/
/// reseed path naturally includes it; a page leaves it alone and takes its own
/// hierarchy fields as a [`PageMeta`]. Not a `#[component]` prop, so (like
/// `TermsCtx`) it needs no `Default`.
#[derive(Clone, Copy)]
struct EditorCtx {
    editor: Signal<EditorHandle>,
    /// Which kind of entry is open (the List and Editor are shared).
    kind: Signal<EntityKind>,
    title: Signal<String>,
    slug: Signal<String>,
    /// Whether the slug still follows the title (see [`editor_fields`]).
    slug_follows: Signal<bool>,
    /// The field the last failed save named, with its message.
    invalid: Signal<Option<Invalid>>,
    status: Signal<String>,
    featured: Signal<Option<api::FeaturedMedia>>,
    current_id: Signal<Option<u64>>,
    editor_session: Signal<u64>,
    terms: TermsCtx,
    saving: Signal<bool>,
    notice: Signal<String>,
    toast: Signal<bool>,
    auth: AuthCtx,
    /// The media picker (Set featured image, Insert image).
    picker: Picker,
    /// The publish date (backdating / scheduling).
    publish: PublishDate,
}

#[component]
pub fn app() -> NodeHandle {
    let view = Signal::new(View::Boot);
    let me_user = Signal::new(Option::<UserDto>::None);
    // Which content type the List + Editor are on (posts vs pages). Boot/login land on
    // the Post list; the "Pages"/"Posts" nav flips it.
    let kind = Signal::new(EntityKind::Post);

    // The login view's message (shared with `AuthCtx::session_expired`); the
    // fields themselves live in `login::login_plate`.
    let login_error = Signal::new(String::new());

    // List view. `posts`/`page_list` back the galley for their respective `kind`;
    // `list_state` is shared (only one entity's list shows at a time). `page_list`
    // doubles as the editor's Parent-picker source.
    let posts = Signal::new(Vec::<PostSummary>::new());
    let page_list = Signal::new(Vec::<api::PageSummary>::new());
    let list_state = Signal::new(Load::Loading);
    // The theme's page templates, for the editor's Template picker. Loaded once when
    // the pages list is first opened (theme metadata, effectively static).
    let templates = Signal::new(Vec::<api::TemplateOption>::new());

    // Editor view. The handle lives in a Signal (Copy) so it flows into every
    // closure freely; `.get()` returns a clone of the underlying `Rc` editor.
    // Markdown shortcuts are the bridge's, not rinch's: only those whose result a
    // save keeps (no `---` rule, `[ ]` task list or `==` highlight). Installed
    // before anything is loaded, as `add_plugin` resets the undo history.
    let editor = Signal::new({
        let handle = create_editor();
        handle.add_plugin(std::rc::Rc::new(bridge::MarkdownShortcuts));
        handle
    });
    let current_id = Signal::new(Option::<u64>::None);
    // A monotonic "editing session" generation, bumped whenever a different document
    // is loaded into the shared editor (open a post / start a new one). A save
    // captures it and, on completion, ignores its own writeback if the generation
    // has moved on — so a slow save that finishes after the user navigated away can
    // never clobber the now-current post's id (see `save_post`).
    let editor_session = Signal::new(0u64);
    let title = Signal::new(String::new());
    let slug = Signal::new(String::new());
    let slug_follows = Signal::new(true);
    let invalid = Signal::new(Option::<Invalid>::None);
    let status = Signal::new(String::new());
    // The post's featured image (Media id + thumbnail url), or None. Set on open,
    // cleared on new, echoed back on save to reconcile the `featured_media` relation.
    let featured = Signal::new(Option::<api::FeaturedMedia>::None);
    // Page-only editor meta (unused while editing a Post): the parent page id (None =
    // top-level), the sibling `menu_order` (held as a String for the number input,
    // parsed on save), and the chosen theme template value ("" = default). Set on
    // open_page/new_page, read on save_page.
    let parent = Signal::new(Option::<u64>::None);
    let menu_order = Signal::new(String::new());
    let template = Signal::new(String::new());
    let page_meta = PageMeta {
        parent,
        menu_order,
        template,
    };
    let saving = Signal::new(false);
    let notice = Signal::new(String::new());
    let toast = Signal::new(false);

    // Settings view (Administrator only). The loaded schema + a `FormValues` handle
    // (the live map the form writes and Save reads) live in signals so the view arm
    // mounts them and the Save handler reads the same `FormValues` back.
    let settings_load = Signal::new(Load::Loading);
    let settings_schema = Signal::new(Option::<FormSchema>::None);
    let settings_values = Signal::new(Option::<FormValues>::None);
    let settings_saving = Signal::new(false);
    // What the settings form is currently editing (site vs a plugin), so its chrome,
    // load, and save target the right endpoint.
    let settings_target = Signal::new(SettingsTarget::Site);
    // The resolved references for the form's id-valued widgets (EntityRef options +
    // MediaPicker thumbnail URLs), set alongside the schema + values on load/save.
    let settings_refs = Signal::new(SettingRefs::default());

    // Plugins view (Administrator only): the list of installed plugins.
    let plugins_list = Signal::new(Vec::<api::PluginDescriptor>::new());
    let plugins_state = Signal::new(Load::Loading);

    // The shared taxonomy vocabulary signals — hoisted above `auth` (SF17) so
    // `AuthCtx::session_expired` can clear them directly: a stale vocabulary
    // surviving a 401/logout would otherwise sit there non-empty, and
    // `load_vocab`'s idempotency guard (`taxonomies.is_empty()`) means it
    // would never re-fetch after the NEXT sign-in — a re-login could see
    // another era's categories/tags. `TermsCtx` below reuses these SAME
    // signal handles (never a second, competing copy).
    let vocab_taxonomies = Signal::new(Vec::<api::TaxonomyDto>::new());
    let vocab_hierarchical_terms = Signal::new(HashMap::<String, Vec<api::TermDto>>::new());
    let vocab_load = Signal::new(VocabLoad::Loading);
    let vocab_gen = Signal::new(0u64);

    // The re-auth routing bundle, shared by every guarded request.
    let auth = AuthCtx {
        view,
        me_user,
        login_error,
        vocab_taxonomies,
        vocab_hierarchical_terms,
        vocab_load,
        vocab_gen,
        site_timezone: Signal::new(String::new()),
    };

    // The media picker (one modal for every "choose an image") and the Media screen.
    let picker = Picker::new(view, auth);
    let media_screen = MediaScreen::new(notice, view, auth);
    let users_screen = UsersScreen::new(view, me_user, auth);
    let profile_screen = ProfileScreen::new(view, me_user, auth);

    // Taxonomy vocabulary + the open post's live category/tag assignment (Inc 3).
    // `terms.notice`/`terms.auth` alias the SAME `notice`/`auth` signals the rest of
    // the editor uses — one error banner, one re-auth path.
    let terms = TermsCtx {
        taxonomies: vocab_taxonomies,
        hierarchical_terms: vocab_hierarchical_terms,
        vocab_load,
        vocab_gen,
        selected_ids: Signal::new(HashSet::<u64>::new()),
        sidecar: Signal::new(HashMap::<u64, api::TermRefDto>::new()),
        staged: Signal::new(Vec::<StagedTag>::new()),
        next_staged_cid: Signal::new(0u64),
        terms_snapshot: Signal::new(Vec::<u64>::new()),
        terms_gen: Signal::new(0u64),
        document: Signal::new(0u64),
        tag_buffer: Signal::new(HashMap::<String, String>::new()),
        suggestions: Signal::new(HashMap::<String, Vec<api::TermDto>>::new()),
        suggest_gen: Signal::new(0u64),
        suggest_active: Signal::new(HashMap::<String, usize>::new()),
        backspace_selected: Signal::new(HashMap::<String, StagedOrAssigned>::new()),
        checklist_filter: Signal::new(HashMap::<String, String>::new()),
        checklist_filter_raw: Signal::new(HashMap::<String, String>::new()),
        checklist_filter_gen: Signal::new(HashMap::<String, u64>::new()),
        missing_term_notice: Signal::new(Option::<u64>::None),
        live_announce: Signal::new(String::new()),
        auth,
    };
    let editor_ctx = EditorCtx {
        editor,
        kind,
        title,
        slug,
        slug_follows,
        invalid,
        status,
        featured,
        current_id,
        editor_session,
        terms,
        saving,
        notice,
        toast,
        auth,
        picker,
        publish: PublishDate::new(),
    };
    // Taxonomy MANAGEMENT (View::Terms/TermEditor) — a separate bundle from
    // `terms` (the post editor's own vocabulary + assignment state); see
    // `TermsViewCtx`'s own doc comment.
    let terms_view = TermsViewCtx {
        active_taxonomy: Signal::new(String::new()),
        list: Signal::new(Vec::<api::TermDto>::new()),
        list_state: Signal::new(Load::Loading),
        term_list_gen: Signal::new(0),
        edit_id: Signal::new(Option::<u64>::None),
        edit_taxonomy: Signal::new(String::new()),
        edit_name: Signal::new(String::new()),
        edit_slug: Signal::new(String::new()),
        edit_description: Signal::new(String::new()),
        edit_parent: Signal::new(Option::<u64>::None),
        edit_rev: Signal::new(0i64),
        saving: Signal::new(false),
        dirty: Signal::new(false),
        visit: Signal::new(0u64),
        terms,
        view,
        notice,
        toast,
        auth,
    };

    // Nav-menu editor (Editor+). One Copy bundle threads the many signals through the
    // two menu views + their helpers (the AuthCtx discipline).
    let menu = MenuCtx::new(view, notice, toast, auth);

    // The host media picker handed to every settings form: open the picker and, on a
    // choice, hand the field's sink the chosen media. Held in a Signal (Copy) so the
    // render closure captures it without moving the non-Copy value.
    let on_pick_media = Signal::new(OnPickMedia::new(move |sink: MediaChosen| {
        picker.open(
            "Choose an image",
            "Use this image",
            std::rc::Rc::new(move |chosen: Chosen| sink(chosen.id, chosen.url)),
        );
    }));

    let widgets_screen = WidgetsScreen::new(notice, view, auth, on_pick_media);
    let comments_screen = CommentsScreen::new(notice, view, auth);

    // Guard a browser tab-close/reload while an edit is unsaved in the menu, term or
    // widget editor (the in-app exit paths are guarded by a confirm; this catches the
    // ones the app can't intercept).
    install_beforeunload_guard(
        menu.view,
        vec![
            (menu.dirty, View::MenuEditor),
            (terms_view.dirty, View::TermEditor),
            (widgets_screen.dirty, View::Widgets),
        ],
    );

    // Boot: pick login vs list from the session cookie (`GET /admin/api/me`).
    spawn_local(async move {
        match api::me().await {
            api::Auth::User(session) => {
                me_user.set(Some(session.user));
                auth.site_timezone.set(session.timezone);
                // Boot/login always land on the Post galley (the module contract). Reset
                // `kind` explicitly so a re-login within the same app instance — after the
                // user had switched to Pages before a logout/session-expiry — doesn't render
                // the stale Pages surface while `load_posts` fills the hidden `posts` signal.
                kind.set(EntityKind::Post);
                load_posts(posts, list_state, auth);
                // The nav names one entry per taxonomy, so fetch the vocabulary
                // now rather than on the first post opened.
                load_vocab(terms, auth);
                view.set(View::List);
            }
            // 401 or any error → show the login view (login surfaces real errors).
            _ => view.set(View::Login),
        }
    });

    let nav = NavCtx {
        view,
        kind,
        editor_session,
        me_user,
        notice,
        auth,
        posts,
        page_list,
        list_state,
        templates,
        terms,
        terms_view,
        menu,
        media: media_screen,
        widgets: widgets_screen,
        comments: comments_screen,
        users: users_screen,
        profile: profile_screen,
        plugins_list,
        plugins_state,
        settings_load,
        settings_schema,
        settings_values,
        settings_refs,
        settings_target,
    };
    // A Memo, so the nav is built once per sign-in, not once per view change.
    let signed_in = Memo::new(move || !matches!(view.get(), View::Boot | View::Login));

    rsx! {
        div { class: "fp-admin",
            if signed_in.get() {
                {admin_nav(__scope, nav)}
            }
            match view.get() {
                View::Boot => div { class: "login",
                    div { class: "ruler" }
                    div { class: "login__stage", p { class: "brand__sub", "loading the composing room" } }
                },

                // ── LOGIN ──────────────────────────────────────────────────────
                View::Login => div { class: "login",
                    div { class: "ruler" }
                    div { class: "login__stage",
                        div { class: "login__plate",
                            div { class: "brand",
                                span { class: "regmark", style: "font-size:1.7rem", "\u{2295}" }
                                h1 { class: "brand__word", "Ferropress" }
                            }
                            p { class: "brand__sub", "composing room" }
                            {login_plate(__scope, auth, kind, posts, list_state, terms)}
                        }
                    }
                    p { class: "login__footer", "build proofs \u{00B7} press live" }
                },

                // ── POST LIST (THE GALLEY) ─────────────────────────────────────
                View::List => div {
                    header { class: "masthead",
                        div { class: "ruler" }
                        div { class: "masthead__bar",
                            span { class: "masthead__here",
                                {move || match kind.get() {
                                    EntityKind::Post => "Posts",
                                    EntityKind::Page => "Pages",
                                }}
                            }
                            span { class: "masthead__spacer" }
                            button {
                                class: "btn btn--primary",
                                style: "width:auto",
                                onclick: move || match kind.get() {
                                    EntityKind::Post => new_post(editor_ctx),
                                    EntityKind::Page => new_page(editor_ctx, page_meta),
                                },
                                {move || match kind.get() {
                                    EntityKind::Post => "\u{002B} New post",
                                    EntityKind::Page => "\u{002B} New page",
                                }}
                            }
                        }
                    }
                    div { class: "wrap",
                        div { class: "galley__head",
                            h2 { class: "galley__title",
                                {move || match kind.get() {
                                    EntityKind::Post => "Posts",
                                    EntityKind::Page => "Pages",
                                }}
                            }
                            span { class: "galley__count",
                                {move || match (list_state.get(), kind.get()) {
                                    (Load::Ready, EntityKind::Post) => {
                                        format!("{} in the galley", posts.get().len())
                                    }
                                    (Load::Ready, EntityKind::Page) => {
                                        format!("{} in the tree", page_list.get().len())
                                    }
                                    _ => String::new(),
                                }}
                            }
                        }
                        if !notice.get().is_empty() {
                            div { class: "galley__state err", {move || notice.get()} }
                        }
                        if matches!(list_state.get(), Load::Loading) {
                            div { class: "galley__state", "Setting the galley\u{2026}" }
                        }
                        if matches!(list_state.get(), Load::Error) {
                            div { class: "galley__state err", "The galley is unavailable right now." }
                        }
                        // Rows for the current entity. The Post galley is flat; the Page
                        // galley is the tree — rows indented by `depth`, server-sorted so a
                        // parent always precedes its children.
                        match kind.get() {
                            EntityKind::Post => div { class: "galley__rows",
                                for row in row_vms(&posts.get()) {
                                    button {
                                        key: row.id,
                                        class: "row",
                                        onclick: {
                                            let id = row.id;
                                            move || open_post(id, editor_ctx)
                                        },
                                        RowLead { url: row.featured_url.clone().unwrap_or_default() }
                                        span {
                                            span { class: "row__title", {row.title} }
                                            span { class: "row__slug", {row.slug_path} }
                                        }
                                        span { class: row.stamp_class, {row.stamp_label} }
                                        span { class: "row__time", {row.time} }
                                        span { class: "row__edit", "Edit \u{2192}" }
                                    }
                                }
                                if matches!(list_state.get(), Load::Ready) && posts.get().is_empty() {
                                    div { class: "galley__state", "No posts yet." }
                                }
                            },
                            EntityKind::Page => div { class: "galley__rows",
                                for row in page_row_vms(&page_list.get()) {
                                    button {
                                        key: row.id,
                                        class: "row",
                                        // Indent by tree depth (inline, overriding the row's
                                        // left padding) so nesting reads at a glance.
                                        style: row.indent,
                                        onclick: {
                                            let id = row.id;
                                            move || open_page(id, editor_ctx, page_meta)
                                        },
                                        RowLead { url: row.featured_url.clone().unwrap_or_default() }
                                        span {
                                            span { class: "row__title", {row.title} }
                                            span { class: "row__slug", {row.path_disp} }
                                        }
                                        span { class: row.stamp_class, {row.stamp_label} }
                                        span { class: "row__time", {row.time} }
                                        span { class: "row__edit", "Edit \u{2192}" }
                                    }
                                }
                                if matches!(list_state.get(), Load::Ready) && page_list.get().is_empty() {
                                    div { class: "galley__state", "No pages yet." }
                                }
                            },
                        }
                    }
                },

                // ── EDITOR (THE SHEET) ─────────────────────────────────────────
                View::Editor => div {
                    header { class: "masthead",
                        div { class: "ruler" }
                        div { class: "masthead__bar",
                            button {
                                class: "btn btn--quiet",
                                onclick: move || {
                                    notice.set(String::new());
                                    before_leaving_editor(kind, terms);
                                    match kind.get() {
                                        EntityKind::Post => load_posts(posts, list_state, auth),
                                        EntityKind::Page => load_pages(page_list, list_state, auth),
                                    }
                                    view.set(View::List);
                                },
                                {move || match kind.get() {
                                    EntityKind::Post => "\u{2190} Posts",
                                    EntityKind::Page => "\u{2190} Pages",
                                }}
                            }
                            span { class: "masthead__sep", "\u{00B7}" }
                            span { class: "masthead__here", {move || masthead_title(&title.get())} }
                            span { class: "masthead__spacer" }
                            button {
                                class: "btn btn--quiet",
                                style: "width:auto",
                                title: {move || editor_send::preview_title(&editor_ctx.status.get(), match kind.get() {
                                    EntityKind::Post => "post",
                                    EntityKind::Page => "page",
                                })},
                                onclick: move || match kind.get() {
                                    EntityKind::Post => preview_post(editor_ctx),
                                    EntityKind::Page => preview_page(editor_ctx, page_meta),
                                },
                                "Preview"
                            }
                            button {
                                class: "btn btn--primary",
                                style: "width:auto",
                                onclick: move || match kind.get() {
                                    EntityKind::Post => save_post(editor_ctx),
                                    EntityKind::Page => save_page(editor_ctx, page_meta),
                                },
                                {move || if saving.get() { "Saving\u{2026}" } else { save_label_now(editor_ctx) }}
                            }
                        }
                    }
                    div { class: "wrap",
                        div { class: "editor__meta",
                            {slug_field(__scope, editor_ctx)}
                            {status_field(__scope, editor_ctx)}
                            {publish_date_field(__scope, editor_ctx)}
                            {featured_field(__scope, editor_ctx)}
                            // ── Page-only hierarchy meta (hidden while editing a Post) ──
                            if matches!(kind.get(), EntityKind::Page) {
                                {page_meta_fields(__scope, editor_ctx, page_meta, page_list, templates)}
                            }
                        }
                        if !notice.get().is_empty() {
                            // C13: matches the role="alert" already given to
                            // View::Terms/TermEditor/TaxonomyPanel's own
                            // notices (SF13) — this was the one surface left
                            // behind, despite carrying two of SF13's OWN named
                            // taxonomy error states (B10b's "category/tag no
                            // longer exists" and the inline-tag archive-path
                            // 409) plus B8's buffer-validation message.
                            div { class: "editor__error", id: editor_fields::ERROR_BANNER_ID, role: "alert", {move || notice.get()} }
                        }
                        {editor_toolbar(__scope, editor, editor_session, notice, auth, picker)}
                        if matches!(kind.get(), EntityKind::Post) {
                            div { class: "editor__body",
                                div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Body, "sheet")},
                                    div { class: "sheet__inner",
                                        // The sheet's headline, not a form field: a plain
                                        // input styled as the title (no label chrome).
                                        input {
                                            class: "sheet__title",
                                            aria-label: "Title",
                                            value: {move || title.get()},
                                            placeholder: "Untitled",
                                            spellcheck: "false",
                                            oninput: move |v: String| editor_fields::retitle(title, slug, slug_follows, v),
                                        }
                                        Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables }
                                    }
                                }
                                div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Terms, "editor__below")},
                                    // C15/B7/Q5: ONE shared live region for every
                                    // chip/checkbox/tag action across BOTH taxonomy
                                    // panels (never per-panel — an action only ever
                                    // touches one taxonomy at a time, so one region
                                    // suffices and avoids two competing announcers).
                                    div { class: "sr-only", aria-live: "polite", {move || terms.live_announce.get()} }
                                    // SF3 remnant: `TaxonomyPanel` only exists per
                                    // ENTRY of `terms.taxonomies` — while that list is
                                    // empty (still loading, genuinely no taxonomies
                                    // configured, OR the fetch failed), there is
                                    // nothing to iterate and so no panel to show a
                                    // Loading/Error/Empty state INSIDE. This covers
                                    // exactly that gap, so a failed load reads as an
                                    // honest error, not silence indistinguishable from
                                    // "no taxonomies exist yet".
                                    if terms.taxonomies.get().is_empty() {
                                        match terms.vocab_load.get() {
                                            VocabLoad::Loading => p { class: "panelstate", "Loading categories\u{2026}" },
                                            VocabLoad::Error => p { class: "panelerror", role: "alert", "Couldn't load categories \u{2014} your existing assignments are preserved." },
                                            VocabLoad::Ready => p { class: "panelstate", "No categories or tags are set up yet." },
                                        }
                                    }
                                    for tax in terms.taxonomies.get() {
                                        TaxonomyPanel { key: tax.id, tax: tax, terms: terms }
                                    }
                                }
                            }
                        } else {
                            div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Body, "sheet")},
                                div { class: "sheet__inner",
                                    // The title is the headline set on the sheet (per the
                                    // mockup). Controlled like the slug field: the reactive
                                    // `value` reflects an `open_page`/`new_page` load and stays
                                    // caret-safe (rinch writes the property only on a real change).
                                    // Typing here live-updates the masthead, which reads the
                                    // same signal.
                                    input {
                                        class: "sheet__title",
                                        aria-label: "Title",
                                        value: {move || title.get()},
                                        placeholder: "Untitled",
                                        spellcheck: "false",
                                        oninput: move |v: String| editor_fields::retitle(title, slug, slug_follows, v),
                                    }
                                    Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables }
                                }
                            }
                        }
                    }
                },

                // ── SETTINGS (THE FORMS DRAWER) — site settings OR plugin config ──
                View::Settings => div {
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
                                {move || match settings_target.get() {
                                    SettingsTarget::Site => "Settings".to_owned(),
                                    SettingsTarget::Plugin { name, .. } => name,
                                }}
                            }
                            span { class: "masthead__spacer" }
                            button {
                                class: "btn btn--primary",
                                style: "width:auto",
                                onclick: move || save_settings(
                                    settings_values, settings_refs, settings_saving, notice, toast,
                                    settings_target.get(), auth,
                                ),
                                {move || if settings_saving.get() { "Saving\u{2026}" } else { "Save changes" }}
                            }
                        }
                    }
                    div { class: "wrap",
                        div { class: "galley__head",
                            h2 { class: "galley__title",
                                {move || match settings_target.get() {
                                    SettingsTarget::Site => "Settings".to_owned(),
                                    SettingsTarget::Plugin { name, .. } => name,
                                }}
                            }
                            span { class: "galley__count",
                                {move || match settings_target.get() {
                                    SettingsTarget::Site => "site configuration".to_owned(),
                                    SettingsTarget::Plugin { .. } => "plugin configuration".to_owned(),
                                }}
                            }
                        }
                        if !notice.get().is_empty() {
                            div { class: "galley__state err", {move || notice.get()} }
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
                            },
                            _ => span {},
                        }
                    }
                },

                // ── PLUGINS (THE CABINET) — pick a plugin to configure ─────────
                View::Media => div { {media_view(__scope, media_screen)} },
                View::Widgets => div { {widgets_view(__scope, widgets_screen)} },
                View::Comments => div { {comments_view(__scope, comments_screen)} },
                View::Users => div { {users_view(__scope, users_screen)} },
                View::Profile => div { {profile_view(__scope, profile_screen)} },

                View::Plugins => div {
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
                                            open_plugin_config(
                                                id.clone(), name.clone(), settings_target,
                                                settings_load, settings_schema, settings_values,
                                                settings_refs, notice, view, auth,
                                            );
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
                },

                // ── MENUS (THE CABINET) — the menus list + location assignment ──
                View::Menus => div {
                    header { class: "masthead",
                        div { class: "ruler" }
                        div { class: "masthead__bar",
                            span { class: "masthead__here", "Menus" }
                            span { class: "masthead__spacer" }
                            {new_menu_button(__scope, menu)}
                        }
                    }
                    div { class: "wrap",
                        // Location assignment (each theme location → a bound menu).
                        div { class: "panel",
                            h2 { class: "panel__title", "Locations" }
                            for row in menu.locations.get() {
                                MenuLocationView { key: row.location.clone(), row: row, lc: LocCtx { list: menu.list, locations: menu.locations, notice: menu.notice, auth: menu.auth } }
                            }
                            if matches!(menu.list_state.get(), Load::Ready) && menu.locations.get().is_empty() {
                                p { class: "panel__note", "This theme declares no menu locations." }
                            }
                            p { class: "panel__note", "A location shows one menu; a menu can fill many locations. Clearing a location falls back to the theme default." }
                        }
                        div { class: "galley__head",
                            h2 { class: "galley__title", "Menus" }
                            span { class: "galley__count",
                                {move || match menu.list_state.get() {
                                    Load::Ready => format!("{} menus", menu.list.get().len()),
                                    _ => String::new(),
                                }}
                            }
                        }
                        if !menu.notice.get().is_empty() {
                            div { class: "galley__state err", {move || menu.notice.get()} }
                        }
                        if matches!(menu.list_state.get(), Load::Loading) {
                            div { class: "galley__state", "Opening the cabinet\u{2026}" }
                        }
                        if matches!(menu.list_state.get(), Load::Error) {
                            div { class: "galley__state err", "Menus are unavailable right now." }
                        }
                        for m in menu.list.get() {
                            button {
                                key: m.id,
                                class: "row", style: "grid-template-columns: 24px 1fr auto auto",
                                onclick: { let id = m.id; move || open_menu_editor(id, menu) },
                                span { class: "row__mark", "\u{2295}" }
                                span {
                                    span { class: "row__title", {m.name.clone()} }
                                    span { class: "row__slug", {m.slug.clone()} }
                                }
                                span { class: "row__time", {format!("{} item{}", m.item_count, if m.item_count == 1 { "" } else { "s" })} }
                                span { class: "row__edit", "Edit \u{2192}" }
                            }
                        }
                        if matches!(menu.list_state.get(), Load::Ready) && menu.list.get().is_empty() {
                            div { class: "galley__state", "No menus yet. Create one to get started." }
                        }
                    }
                },

                // ── MENU EDITOR (THE ROUTING TABLE) — one menu's item tree ──────
                View::MenuEditor => div {
                    header { class: "masthead",
                        div { class: "ruler" }
                        div { class: "masthead__bar",
                            button {
                                class: "btn btn--quiet",
                                onclick: move || leave_menu_editor(menu),
                                "\u{2190} Menus"
                            }
                            span { class: "masthead__sep", "\u{00B7}" }
                            span { class: "masthead__here",
                                {move || { let n = menu.name.get(); if n.is_empty() { "Menu".to_owned() } else { n } }}
                            }
                            span { class: "masthead__spacer" }
                            button {
                                class: "btn btn--primary", style: "width:auto",
                                onclick: move || save_menu(menu),
                                {move || if menu.saving.get() { "Saving\u{2026}" } else { "Save menu" }}
                            }
                        }
                    }
                    div { class: "wrap",
                        div { class: "editor__meta",
                            div { class: "metaitem",
                                TextInput {
                                    label: "Name", style: "width:16rem",
                                    value_fn: move || menu.name.get(),
                                    oninput: move |v: String| { if menu.saving.get() { return; } menu.name.set(v); menu.dirty.set(true); },
                                }
                            }
                            div { class: "metaitem",
                                TextInput {
                                    label: "Slug", class: "field__mono", style: "width:12rem",
                                    spellcheck: false,
                                    value_fn: move || menu.slug.get(),
                                    oninput: move |v: String| { if menu.saving.get() { return; } menu.slug.set(v); menu.dirty.set(true); },
                                }
                            }
                            span { class: "masthead__spacer", style: "flex:1" }
                            button {
                                class: "btn btn--danger",
                                onclick: move || delete_menu_clicked(menu),
                                "Delete menu"
                            }
                        }
                        if !menu.notice.get().is_empty() {
                            // C13 (same gap, same fix): every other
                            // `.editor__error` in the admin now has
                            // role="alert" — this was the one other surface
                            // still missing it.
                            div { class: "editor__error", role: "alert", {move || menu.notice.get()} }
                        }
                        if matches!(menu.load.get(), Load::Loading) {
                            div { class: "galley__state", "Loading the menu\u{2026}" }
                        }
                        if matches!(menu.load.get(), Load::Error) {
                            div { class: "galley__state err", "This menu couldn't be loaded \u{2014} go back and try again." }
                        }
                        // The item tree — only when the menu loaded cleanly, so a Save can
                        // never PUT a forest derived from an errored/empty load (must-fix M1).
                        if matches!(menu.load.get(), Load::Ready) {
                            // WordPress's "Automatically add new top-level pages to this menu".
                            div { class: "menucfg",
                                Switch {
                                    label: "Automatically add new top-level pages to this menu",
                                    "title": "New top-level pages are added to this menu automatically",
                                    checked_fn: move || menu.auto_add.get(),
                                    onchange: move || { if menu.saving.get() { return; } menu.auto_add.update(|on| *on = !*on); menu.dirty.set(true); },
                                }
                            }
                            div { class: "menubar",
                                span { class: "galley__count",
                                    {move || { let n = menu.tree.get().len(); if n == 0 { String::new() } else { format!("{} item{}", n, if n == 1 { "" } else { "s" }) } }}
                                }
                                button {
                                    class: "btn btn--ghost", style: "width:auto",
                                    onclick: move || open_picker(menu, terms),
                                    "\u{002B} Add item"
                                }
                            }
                            ul { class: "tree",
                                for row in menu.tree.get() {
                                    // The insert-between gap is the FIRST child + carries the
                                    // for-item key (so it moves with its row); MenuRowView follows.
                                    DropGap {
                                        key: row.cid.clone(),
                                        cid: row.cid.clone(),
                                        tree: menu.tree,
                                        dirty: menu.dirty,
                                        saving: menu.saving,
                                        drag: menu.drag,
                                        drop_hint: menu.drop_hint,
                                    }
                                    MenuRowView {
                                        cid: row.cid.clone(),
                                        kind: row.kind.clone(),
                                        resolved: row.resolved.clone(),
                                        edits: menu.edits,
                                        tree: menu.tree,
                                        dirty: menu.dirty,
                                        saving: menu.saving,
                                        drag: menu.drag,
                                        drop_hint: menu.drop_hint,
                                    }
                                }
                                // The trailing drop zone: drop here to append at the top level.
                                // STATIC (after the `for`), so it needs no per-row key.
                                li {
                                    class: {move || if menu.drop_hint.get() == "end" { "dropgap dropgap--end is-hint" } else { "dropgap dropgap--end" }},
                                    ondragenter: move || menu.drop_hint.set("end".to_owned()),
                                    ondragleave: move || { if menu.drop_hint.get() == "end" { menu.drop_hint.set(String::new()); } },
                                    ondrop: move || apply_drop(menu.saving, menu.tree, menu.dirty, menu.drag, menu.drop_hint, DropDest::End),
                                }
                            }
                            if menu.tree.get().is_empty() {
                                div { class: "emptytree", "This menu is empty. Add a page, post, or custom link." }
                            }
                            div { class: "savebar",
                                if menu.dirty.get() {
                                    span { class: "dirtydot", "\u{25CF} unsaved changes" }
                                }
                            }
                        }
                    }
                },

                // ── TAXONOMY MANAGEMENT (THE VOCABULARY) — see `terms_list` ──
                View::Terms => div { {terms_list(__scope, terms_view)} },

                // ── TERM EDITOR (CREATE / EDIT ONE CATEGORY OR TAG) ─────────────
                // `edit_id: None` = create (SF11: empty slug field, "auto from name"
                // placeholder); `Some` = edit (slug pre-filled + controlled — an edit's
                // empty slug means "keep the stored slug" server-side, so a cleared
                // field blocks Save rather than silently lying about what it shows).
                View::TermEditor => div {
                    header { class: "masthead",
                        div { class: "ruler" }
                        div { class: "masthead__bar",
                            button {
                                class: "btn btn--quiet",
                                onclick: move || leave_term_editor(terms_view),
                                {move || format!(
                                    "\u{2190} {}",
                                    taxonomy_label(&terms_view.terms.taxonomies.get(), &terms_view.edit_taxonomy.get()),
                                )}
                            }
                            span { class: "masthead__sep", "\u{00B7}" }
                            span { class: "masthead__here",
                                {move || { let n = terms_view.edit_name.get(); if n.trim().is_empty() { "Untitled".to_owned() } else { n } }}
                            }
                            span { class: "masthead__spacer" }
                            button {
                                class: "btn btn--primary", style: "width:auto",
                                onclick: move || save_term(terms_view),
                                {move || if terms_view.saving.get() { "Saving\u{2026}" } else { "Save" }}
                            }
                        }
                    }
                    div { class: "wrap",
                        if !terms_view.notice.get().is_empty() {
                            div { class: "editor__error", role: "alert", {move || terms_view.notice.get()} }
                        }
                        {term_fields(__scope, terms_view)}
                        div { class: "savebar",
                            if terms_view.edit_id.get().is_some() {
                                button {
                                    class: "btn btn--danger",
                                    onclick: move || delete_term_clicked(terms_view),
                                    {move || format!(
                                        "Delete {}",
                                        singularize(&taxonomy_label(&terms_view.terms.taxonomies.get(), &terms_view.edit_taxonomy.get())),
                                    )}
                                }
                            }
                            if terms_view.dirty.get() {
                                span { class: "dirtydot", "\u{25CF} unsaved changes" }
                            }
                        }
                    }
                },
            }

            // The link-candidate picker (reuses the media-modal chrome). Mounted only while
            // open AND on the MenuEditor view, so a session-expiry / navigation dismisses it.
            if menu.picker_open.get() && matches!(view.get(), View::MenuEditor) {
                // Escape closes it. The overlay covers the viewport and is focusable
                // (`tabindex=-1`), so a click anywhere in it keeps the focus inside and
                // its `onkeydown` hears Escape from every field and button in it.
                div { class: "media-modal", tabindex: "-1",
                    onkeydown: move |k: &KeyEventData| {
                        if k.key != "Escape" {
                            return false;
                        }
                        close_picker(menu);
                        true
                    },
                    div { class: "media-modal__plate", role: "dialog", aria-modal: "true", aria-label: "Add a menu item",
                        div { class: "media-modal__head",
                            h3 { class: "media-modal__title", "Add a menu item" }
                            button { class: "btn btn--quiet", onclick: move || close_picker(menu), "\u{2715}" }
                        }
                        div { class: "media-modal__body",
                            div { class: "tabs",
                                button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Pages)}, onclick: move || switch_picker_tab(menu, PickerTab::Pages), "Pages" }
                                button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Posts)}, onclick: move || switch_picker_tab(menu, PickerTab::Posts), "Posts" }
                                button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Categories)}, onclick: move || switch_picker_tab(menu, PickerTab::Categories), "Categories" }
                                button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Tags)}, onclick: move || switch_picker_tab(menu, PickerTab::Tags), "Tags" }
                                button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Custom)}, onclick: move || switch_picker_tab(menu, PickerTab::Custom), "Custom link" }
                            }
                            // Search box (every tab but Custom) — the SAME `reload_candidates`
                            // every searchable tab shares; the server's own `q` does the
                            // filtering (never a client-side re-filter, B3/SF8).
                            if menu.picker_tab.get().is_searchable() {
                                div { class: "pickerfield",
                                    // A plain input: it is named by `aria-label` with no
                                    // visible label, which `TextInput` can't express.
                                    input {
                                        class: "input", r#type: "search", placeholder: "Search\u{2026}",
                                        aria-label: "Search menu targets",
                                        value: {move || menu.picker_query.get()},
                                        oninput: move |v: String| { menu.picker_query.set(v); reload_candidates(menu); },
                                    }
                                }
                            }
                            if matches!(menu.candidates_state.get(), Load::Loading) && menu.picker_tab.get().is_searchable() {
                                div { class: "media-modal__state", "Loading targets\u{2026}" }
                            }
                            // Every searchable tab: click a candidate to TOGGLE its checkbox (the
                            // picker stays open); "Add N selected" in the footer commits them all
                            // at once. An EXHAUSTIVE match — no wildcard arm, so a new PickerTab
                            // variant is a compile error here until it's given real handling.
                            match menu.picker_tab.get() {
                                PickerTab::Pages => div {
                                    for c in menu.candidates.get().pages {
                                        CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: String::new() }
                                    }
                                    if matches!(menu.candidates_state.get(), Load::Ready) && menu.candidates.get().pages.is_empty() {
                                        div { class: "truncnote", "No matching pages." }
                                    }
                                },
                                PickerTab::Posts => div {
                                    for c in menu.candidates.get().posts {
                                        CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: String::new() }
                                    }
                                    if menu.candidates.get().posts_truncated {
                                        div { class: "truncnote", "More posts exist \u{2014} refine your search." }
                                    }
                                    if matches!(menu.candidates_state.get(), Load::Ready) && menu.candidates.get().posts.is_empty() {
                                        div { class: "truncnote", "No matching posts." }
                                    }
                                },
                                // B3/SF8: Categories/Tags both browse `LinkCandidates::terms`,
                                // split by whether the candidate's OWNING taxonomy is
                                // hierarchical — looked up against the shared vocabulary
                                // (`terms.taxonomies`), never a hardcoded "category"/"tag" key.
                                // C1's fix: these two arms are the ONLY ones that also depend
                                // on a SECOND, independently-fetched DTO (`terms.taxonomies`,
                                // via `load_vocab`) rather than just `menu.candidates`
                                // (`reload_candidates`) — the two fetches are never joined, and
                                // the vocab fetch is 2+ sequential round trips vs. the
                                // candidates fetch's 1, so it is the COMMON case, not a rare
                                // one, for `candidates_state` to reach `Ready` while
                                // `terms.taxonomies` is still unresolved. Classifying a term's
                                // taxonomy while the vocab is unresolved defaults every term to
                                // "flat" (`taxonomy_is_hierarchical`'s own documented fallback),
                                // so real categories would misfile under Tags and Categories
                                // would falsely claim "No matching categories." — a display gate
                                // on `terms.vocab_load` is the proportionate fix (the blast-radius
                                // lens found the underlying `LinkTarget::Term{id}` write is
                                // unaffected either way, so this is purely about not showing the
                                // user a wrong picture while it settles).
                                PickerTab::Categories => div {
                                    if matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                        div { class: "media-modal__state", "Loading categories\u{2026}" }
                                    }
                                    if !matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                        for c in term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), true) {
                                            let ind = format!("padding-left: {:.2}rem", 0.25 + c.depth.unwrap_or(0) as f32 * 1.25);
                                            CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: ind }
                                        }
                                        if matches!(menu.candidates_state.get(), Load::Ready) && term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), true).is_empty() {
                                            div { class: "truncnote", "No matching categories." }
                                        }
                                    }
                                },
                                PickerTab::Tags => div {
                                    if matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                        div { class: "media-modal__state", "Loading tags\u{2026}" }
                                    }
                                    if !matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                        for c in term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), false) {
                                            CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: String::new() }
                                        }
                                        if matches!(menu.candidates_state.get(), Load::Ready) && term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), false).is_empty() {
                                            div { class: "truncnote", "No matching tags." }
                                        }
                                    }
                                },
                                PickerTab::Custom => div {
                                    div { class: "pickerfield",
                                        TextInput {
                                            label: "URL", class: "field__mono",
                                            placeholder: "/free-reads or https://\u{2026}",
                                            spellcheck: false, inputmode: "url",
                                            value_fn: move || menu.custom_url.get(),
                                            oninput: move |v: String| menu.custom_url.set(v),
                                            onsubmit: move || add_custom_item(menu),
                                        }
                                    }
                                    div { class: "pickerfield",
                                        TextInput {
                                            label: "Label", placeholder: "Free Reads",
                                            value_fn: move || menu.custom_label.get(),
                                            oninput: move |v: String| menu.custom_label.set(v),
                                            onsubmit: move || add_custom_item(menu),
                                        }
                                    }
                                    if !menu.picker_err.get().is_empty() {
                                        p { class: "note", {move || menu.picker_err.get()} }
                                    }
                                    button { class: "btn btn--primary", style: "width:auto", onclick: move || add_custom_item(menu), "Add custom link" }
                                },
                            }
                        }
                        div { class: "media-modal__foot",
                            // Bulk "Add to menu" for every searchable tab (the Custom tab has its
                            // own "Add custom link" button in its form).
                            if menu.picker_tab.get().is_searchable() {
                                button {
                                    class: "btn btn--primary", style: "width:auto",
                                    onclick: move || add_selected_items(menu, terms),
                                    {move || { let n = menu.picker_selected.get().len(); if n == 0 { "Add to menu".to_owned() } else { format!("Add {n} selected") } }}
                                }
                            }
                            button { class: "btn btn--quiet", style: "width:auto", onclick: move || close_picker(menu), "Done" }
                        }
                    }
                }
            }

            // The media-library picker modal (a MediaPicker "Choose" button opens it).
            // The media picker, over whichever view opened it.
            {media_picker(__scope, picker)}

            // SF16: role="status" so a save/delete outcome is announced — before this
            // the toast was a purely visual cue (a view switch also drops focus to
            // `document.body` with nothing spoken).
            div {
                class: {move || if toast.get() { "toast is-shown" } else { "toast" }},
                role: "status",
                span { class: "regmark", style: "font-size:.85rem", "\u{2295}" }
                "Saved"
            }
        }
    }
}

/// A galley row's presentation fields, precomputed so the reactive `for` body reads
/// each one exactly once (each `{…}` child moves its value; a shared `post.status`
/// used for both the stamp class and label would double-move).
#[derive(Clone, PartialEq)]
struct RowVm {
    id: u64,
    title: String,
    slug_path: String,
    stamp_class: &'static str,
    stamp_label: String,
    time: String,
    /// Featured-image thumbnail URL, if the post has one.
    featured_url: Option<String>,
}

fn row_vms(posts: &[PostSummary]) -> Vec<RowVm> {
    posts
        .iter()
        .map(|p| RowVm {
            id: p.id,
            title: p.title.clone(),
            slug_path: format!("/{}", p.slug),
            stamp_class: api::status_stamp_class(&p.status),
            stamp_label: api::status_label(&p.status),
            time: api::fmt_relative(p.updated_at),
            featured_url: p.featured_media.as_ref().map(|f| f.url.clone()),
        })
        .collect()
}

/// A page-galley row's presentation fields (mirrors [`RowVm`], plus the tree
/// `indent`). `path_disp` is the full nested permalink; `indent` is an inline
/// `padding-left` derived from the page's depth so nesting reads at a glance.
#[derive(Clone, PartialEq)]
struct PageRowVm {
    id: u64,
    title: String,
    path_disp: String,
    stamp_class: &'static str,
    stamp_label: String,
    time: String,
    featured_url: Option<String>,
    indent: String,
}

fn page_row_vms(pages: &[api::PageSummary]) -> Vec<PageRowVm> {
    pages
        .iter()
        .map(|p| PageRowVm {
            id: p.id,
            title: p.title.clone(),
            path_disp: format!("/{}", p.path),
            stamp_class: api::status_stamp_class(&p.status),
            stamp_label: api::status_label(&p.status),
            time: api::fmt_relative(p.updated_at),
            featured_url: p.featured_media.as_ref().map(|f| f.url.clone()),
            indent: format!("padding-left: {:.2}rem", 0.25 + p.depth as f32 * 1.25),
        })
        .collect()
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

/// The galley-row leading cell (shared by the post and page lists): the featured-image
/// thumbnail when `url` is non-empty, else the registration crosshair. A one-shot
/// choice — a keyed row is rebuilt, not patched, when its data changes.
#[component]
fn RowLead(url: String) -> NodeHandle {
    if url.is_empty() {
        rsx! { span { class: "row__mark", "\u{2295}" } }
    } else {
        rsx! { img { class: "row__thumb", src: url, alt: "" } }
    }
}

/// Fetch the post list into `posts`, tracking `state`. A 401 routes back to login
/// (an expired session), NOT a false "galley unavailable" outage.
fn load_posts(posts: Signal<Vec<PostSummary>>, state: Signal<Load>, auth: AuthCtx) {
    state.set(Load::Loading);
    spawn_local(async move {
        match api::list_posts().await {
            Ok(list) => {
                posts.set(list);
                state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => state.set(Load::Error),
        }
    });
}

/// Fetch the page list into `pages`, tracking `state`. A 401 routes back to login (an
/// expired session), NOT a false outage. Mirrors [`load_posts`].
fn load_pages(pages: Signal<Vec<api::PageSummary>>, state: Signal<Load>, auth: AuthCtx) {
    state.set(Load::Loading);
    spawn_local(async move {
        match api::list_pages().await {
            Ok(list) => {
                pages.set(list);
                state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => state.set(Load::Error),
        }
    });
}

/// Fetch the theme's page templates into `templates` for the editor's Template picker.
/// Best-effort and idempotent: skips the fetch when already loaded (theme metadata is
/// ~static), routes a 401 to login, and on any other failure leaves the list empty (the
/// picker offers only what loaded; a save then defaults the template) rather than
/// blocking the page list.
fn load_templates(templates: Signal<Vec<api::TemplateOption>>, auth: AuthCtx) {
    if !templates.get().is_empty() {
        return;
    }
    spawn_local(async move {
        match api::list_templates().await {
            Ok(list) => templates.set(list),
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        AuthCtx, MenuCtx, RowKind, View, add_row, api, candidate_kind_of,
        resolve_delete_term_identity, seed_tree_from_detail,
    };
    use rinch::Scope;
    use rinch::prelude::Signal;

    fn term(id: u64, name: &str, parent: Option<u64>) -> api::TermDto {
        api::TermDto {
            id,
            slug: String::new(),
            name: name.to_owned(),
            description: String::new(),
            parent,
            depth: 0,
            count: 0,
            rev: 0,
        }
    }

    // S4/B3: an EXHAUSTIVE table over every `LinkCandidate::kind` string the
    // server can send, plus a genuinely unrecognized one — the regression
    // guard against ever silently defaulting an unknown kind to Post again.
    // Exercises `candidate_kind_of` (the pure decision) directly —
    // `candidate_kind` itself additionally logs on the `None` arm via
    // `web_sys::console`, which aborts outside a real wasm/JS environment
    // and so can't run under this crate's native test target.
    #[test]
    fn candidate_kind_maps_every_known_kind_and_skips_unknown() {
        assert_eq!(candidate_kind_of("page", 1), Some(RowKind::Page(1)));
        assert_eq!(candidate_kind_of("post", 2), Some(RowKind::Post(2)));
        assert_eq!(candidate_kind_of("term", 3), Some(RowKind::Term(3)));
        assert_eq!(candidate_kind_of("comment", 4), None);
        assert_eq!(candidate_kind_of("", 5), None);
    }

    // B3: dedupe against the tree compares the WHOLE `RowKind` (variant +
    // id), never the bare id alone — a Term and a Post sharing the SAME
    // numeric id (entirely possible; they're different object types) must
    // never be treated as "the same item already in the menu".
    #[test]
    fn row_kind_equality_is_kind_aware_not_just_id_aware() {
        assert_ne!(RowKind::Term(7), RowKind::Post(7));
        assert_ne!(RowKind::Term(7), RowKind::Page(7));
        assert_ne!(RowKind::Post(7), RowKind::Page(7));
        assert_eq!(RowKind::Term(7), RowKind::Term(7));
    }

    // Review C8/C11: the delete-confirm's name/destination must come from the
    // term's STORED data, never a live, possibly-unsaved edit — even when the
    // live values differ from what's stored (the exact dirty-then-delete
    // sequence the finding describes).
    #[test]
    fn delete_term_identity_prefers_stored_over_a_dirty_live_edit() {
        let list = vec![
            term(1, "Fiction", None),
            term(2, "Engine Room", None),
            term(3, "Sea Stories", Some(1)),
        ];
        // The user changed the Name field and the Parent dropdown to id 2
        // ("Engine Room") but never clicked Save — the term's REAL stored
        // name/parent (what the server will actually re-home children under)
        // is still "Sea Stories" / id 1 ("Fiction").
        let (name, parent) =
            resolve_delete_term_identity(3, &list, "Renamed In Progress".to_owned(), Some(2));
        assert_eq!(name, "Sea Stories");
        assert_eq!(parent, Some(1));
    }

    #[test]
    fn delete_term_identity_falls_back_to_live_when_the_term_is_not_in_the_loaded_list() {
        let list = vec![term(1, "Fiction", None)];
        let (name, parent) =
            resolve_delete_term_identity(99, &list, "Only Known Locally".to_owned(), Some(1));
        assert_eq!(name, "Only Known Locally");
        assert_eq!(parent, Some(1));
    }

    /// Menu state built under a long-lived `state` scope, as `app()` builds it.
    fn menu_in(state: &Scope) -> MenuCtx {
        state.run(|| {
            let auth = AuthCtx::default();
            MenuCtx::new(
                auth.view,
                Signal::new(String::new()),
                Signal::new(false),
                auth,
            )
        })
    }

    /// A menu load/save/delete resolving after the user left through the nav
    /// must not touch the editor or navigate: `on_visit` holds only while the
    /// SAME editor visit is showing — not after leaving, and not after coming
    /// back to another (or the same) menu, which is a new visit.
    #[test]
    fn a_menu_editor_visit_ends_when_the_user_leaves_or_reopens() {
        let state = Scope::new();
        let menu = menu_in(&state);
        state.run(|| {
            let visit = menu.begin_visit();
            menu.view.set(View::MenuEditor);
            assert!(menu.on_visit(visit));

            menu.view.set(View::List);
            assert!(!menu.on_visit(visit), "left through the nav");

            let next = menu.begin_visit();
            menu.view.set(View::MenuEditor);
            assert!(
                !menu.on_visit(visit),
                "back in the editor, but a newer visit"
            );
            assert!(menu.on_visit(next));
        });
        state.dispose();
    }

    /// "Add to menu" runs inside the picker modal's own scope, which closing the picker
    /// disposes. The new row's edit signals must outlive it: they are held by
    /// `menu.edits`, and the row's label input reads them right after.
    #[test]
    fn a_row_added_from_a_short_lived_scope_keeps_its_edit_signals() {
        let state = Scope::new();
        let menu = menu_in(&state);
        let picker = Scope::new();
        picker.run(|| {
            add_row(
                menu,
                RowKind::Custom,
                None,
                "Docs".to_owned(),
                "/docs".to_owned(),
            );
        });
        picker.dispose();

        let edit = menu
            .edits
            .get()
            .values()
            .next()
            .copied()
            .expect("a row was added");
        assert_eq!(edit.label.try_get().as_deref(), Some("Docs"));
        assert_eq!(edit.url.try_get().as_deref(), Some("/docs"));
        assert_eq!(edit.new_tab.try_get(), Some(false));
    }

    /// A load or post-save re-seed can also run under a scope that ends (the view that
    /// fired it); the rows it builds must still belong to the menu state.
    #[test]
    fn a_reseed_from_a_short_lived_scope_keeps_its_edit_signals() {
        let state = Scope::new();
        let menu = menu_in(&state);
        let detail = api::MenuDetail {
            id: 7,
            slug: "main".to_owned(),
            name: "Main".to_owned(),
            auto_add_pages: false,
            items: vec![api::MenuItemNode {
                id: Some(1),
                client_id: "1".to_owned(),
                parent_client_id: None,
                label: "Home".to_owned(),
                target: api::LinkTarget::Custom {
                    url: "/".to_owned(),
                },
                new_tab: true,
                resolved: None,
            }],
        };
        let view = Scope::new();
        view.run(|| seed_tree_from_detail(menu, detail));
        view.dispose();

        let edit = menu
            .edits
            .get()
            .get("1")
            .copied()
            .expect("the item was seeded");
        assert_eq!(edit.label.try_get().as_deref(), Some("Home"));
        assert_eq!(edit.new_tab.try_get(), Some(true));
    }
}

/// Whether this user's role may upload and manage media (`UploadMedia`: Author+). A
/// display hint like [`is_admin`]; the server enforces the capability.
fn can_upload_media(user: &Option<UserDto>) -> bool {
    matches!(
        user.as_ref().map(|u| u.role.as_str()),
        Some("author") | Some("editor") | Some("administrator")
    )
}

/// Whether the signed-in user is an Administrator — the only role that manages
/// settings. Decides whether to show the Settings nav; the server enforces
/// `ManageSettings` on the endpoints regardless.
fn is_admin(user: &Option<UserDto>) -> bool {
    user.as_ref()
        .map(|u| u.role == "administrator")
        .unwrap_or(false)
}

/// Switch to the Plugins view and (re)load the installed-plugin list.
fn open_plugins(
    list: Signal<Vec<api::PluginDescriptor>>,
    state: Signal<Load>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    view.set(View::Plugins);
    load_plugins(list, state, auth);
}

/// Fetch the installed-plugin list into `list`, tracking `state`. A 401 routes back
/// to login; any other failure shows the error state.
fn load_plugins(list: Signal<Vec<api::PluginDescriptor>>, state: Signal<Load>, auth: AuthCtx) {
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

/// Switch the List view to the POSTS galley and (re)load it.
fn open_posts_list(
    kind: Signal<EntityKind>,
    posts: Signal<Vec<PostSummary>>,
    state: Signal<Load>,
    terms: TermsCtx,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    kind.set(EntityKind::Post);
    view.set(View::List);
    load_posts(posts, state, auth);
    // Q2: pre-warm the shared vocabulary from the Posts galley too (idempotent —
    // `open_post`/`new_post` already guarantee it's loaded by the time a panel
    // could render, so this is a head start, not a correctness requirement).
    load_vocab(terms, auth);
}

/// Switch the List view to the PAGES galley and (re)load it, plus the theme's page
/// templates (so the editor's Template picker is ready when a page is opened).
#[allow(clippy::too_many_arguments)]
fn open_pages_list(
    kind: Signal<EntityKind>,
    pages: Signal<Vec<api::PageSummary>>,
    state: Signal<Load>,
    templates: Signal<Vec<api::TemplateOption>>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    kind.set(EntityKind::Page);
    view.set(View::List);
    load_pages(pages, state, auth);
    load_templates(templates, auth);
}

/// Switch to the Settings view for the SITE settings and (re)load its schema + values.
#[allow(clippy::too_many_arguments)]
fn open_settings(
    load: Signal<Load>,
    schema: Signal<Option<FormSchema>>,
    values: Signal<Option<FormValues>>,
    refs: Signal<SettingRefs>,
    target: Signal<SettingsTarget>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    target.set(SettingsTarget::Site);
    view.set(View::Settings);
    load_settings(load, schema, values, refs, SettingsTarget::Site, auth);
}

/// Switch to the Settings view for a specific PLUGIN's config and (re)load it. Reuses
/// the exact same form pipeline as the site settings — only the endpoint differs.
#[allow(clippy::too_many_arguments)]
fn open_plugin_config(
    id: String,
    name: String,
    target: Signal<SettingsTarget>,
    load: Signal<Load>,
    schema: Signal<Option<FormSchema>>,
    values: Signal<Option<FormValues>>,
    refs: Signal<SettingRefs>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    let t = SettingsTarget::Plugin { id, name };
    target.set(t.clone());
    view.set(View::Settings);
    load_settings(load, schema, values, refs, t, auth);
}

/// Fetch the schema + current values for `target` (site or a plugin). On success
/// stores the schema + a fresh `FormValues` handle (the live map the form writes and
/// Save reads). A 401 routes back to login; any other failure shows the error state.
#[allow(clippy::too_many_arguments)]
fn load_settings(
    load: Signal<Load>,
    schema: Signal<Option<FormSchema>>,
    values: Signal<Option<FormValues>>,
    refs: Signal<SettingRefs>,
    target: SettingsTarget,
    auth: AuthCtx,
) {
    load.set(Load::Loading);
    spawn_local(async move {
        let result = match &target {
            SettingsTarget::Site => api::get_settings().await,
            SettingsTarget::Plugin { id, .. } => api::get_plugin_settings(id).await,
        };
        match result {
            Ok(dto) => {
                // Set refs + schema BEFORE flipping to Ready so the form mounts with
                // its picker options in place (the mount reads all three).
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

/// Persist the settings form to `target`: snapshot the live `FormValues`, PUT it to
/// the site or plugin endpoint, and on success stamp the save toast and re-seed the
/// form from the server's (validated + normalized, e.g. clamped) values. A 401 routes
/// back to login; a validation error (400) surfaces its message.
#[allow(clippy::too_many_arguments)]
fn save_settings(
    values: Signal<Option<FormValues>>,
    refs: Signal<SettingRefs>,
    saving: Signal<bool>,
    notice: Signal<String>,
    toast: Signal<bool>,
    target: SettingsTarget,
    auth: AuthCtx,
) {
    if saving.get() {
        return;
    }
    let Some(form) = values.get() else {
        return;
    };
    let snapshot = form.snapshot();
    notice.set(String::new());
    saving.set(true);
    spawn_local(async move {
        let result = match &target {
            SettingsTarget::Site => api::put_settings(snapshot).await,
            SettingsTarget::Plugin { id, .. } => api::put_plugin_settings(id, snapshot).await,
        };
        saving.set(false);
        match result {
            Ok(dto) => {
                // Re-seed from the server's normalized values so the form shows the
                // authoritative result (a clamped number, a dropped unknown key). Refs
                // are re-seeded too (a newly-referenced media resolves its thumbnail);
                // set refs before values so the re-mount has them.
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

/// Open the media picker to set the post's featured image: an image already in the
/// library, or one uploaded from the picker's Upload tab — never a second copy of an
/// image that is already there.
///
/// If the editor has moved to a DIFFERENT document by the time the choice lands
/// (tracked via `editor_session`, like [`save_post`]'s stale guard), it is dropped
/// rather than featured on whatever post is now open.
fn set_featured_via_picker(ectx: EditorCtx) {
    let EditorCtx {
        featured,
        editor_session,
        picker,
        ..
    } = ectx;
    let pick_gen = editor_session.get();
    picker.open(
        "Featured image",
        "Set featured image",
        std::rc::Rc::new(move |chosen: Chosen| {
            if let Some(f) = featured_choice(&chosen, pick_gen, editor_session.get()) {
                featured.set(Some(f));
            }
        }),
    );
}

/// The editor masthead's "you are here" label — the post title, or a neutral
/// placeholder while it's still empty (a fresh post, or one whose title was cleared).
fn masthead_title(title: &str) -> String {
    if title.trim().is_empty() {
        "Untitled".to_owned()
    } else {
        title.to_owned()
    }
}

/// The masthead avatar letter — the display name's (or username's) first char.
fn avatar_initial(user: &Option<UserDto>) -> String {
    user.as_ref()
        .and_then(|u| {
            u.display_name
                .chars()
                .next()
                .or_else(|| u.username.chars().next())
        })
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default()
}

/// The signed-in user's display name (falls back to the username).
fn display_name(user: &Option<UserDto>) -> String {
    user.as_ref()
        .map(|u| {
            if u.display_name.is_empty() {
                u.username.clone()
            } else {
                u.display_name.clone()
            }
        })
        .unwrap_or_default()
}

// ============================================================================
// Taxonomy MANAGEMENT (View::Terms / View::TermEditor) — Inc 3 S3. A separate
// surface from `TaxonomyPanel` (the post editor's assignment checklist/tags):
// this is where categories and tags themselves are created, renamed,
// re-parented, and deleted. SF14e: every visible string comes from
// `TaxonomyDto.label` — never the literal "Term"/"Terms".
// ============================================================================

/// Whether the taxonomy currently open in the editor is hierarchical — gates
/// the Parent field (SF10: a flat taxonomy's terms have none).
fn term_editor_taxonomy_hierarchical(tv: TermsViewCtx) -> bool {
    let key = tv.edit_taxonomy.get();
    tv.terms
        .taxonomies
        .get()
        .iter()
        .any(|t| t.key == key && t.hierarchical)
}

/// Open the create form for the currently active taxonomy (SF11: CREATE mode
/// — an empty slug field with the "auto from name" placeholder).
fn new_term_editor(tv: TermsViewCtx) {
    tv.notice.set(String::new());
    tv.edit_id.set(None);
    tv.edit_taxonomy.set(tv.active_taxonomy.get());
    tv.edit_name.set(String::new());
    tv.edit_slug.set(String::new());
    tv.edit_description.set(String::new());
    tv.edit_parent.set(None);
    tv.edit_rev.set(0);
    tv.dirty.set(false);
    tv.begin_visit();
    tv.view.set(View::TermEditor);
}

/// Open the edit form for one existing term, looked up fresh from the loaded
/// list by id (SF11: EDIT mode — the slug field is pre-filled + controlled,
/// never re-derived from a changed name).
fn open_term_editor_by_id(tv: TermsViewCtx, id: u64) {
    let Some(term) = tv.list.get().into_iter().find(|t| t.id == id) else {
        return;
    };
    tv.notice.set(String::new());
    tv.edit_id.set(Some(term.id));
    tv.edit_taxonomy.set(tv.active_taxonomy.get());
    tv.edit_name.set(term.name);
    tv.edit_slug.set(term.slug);
    tv.edit_description.set(term.description);
    tv.edit_parent.set(term.parent);
    tv.edit_rev.set(term.rev);
    tv.dirty.set(false);
    tv.begin_visit();
    tv.view.set(View::TermEditor);
}

/// Leave the term editor, confirming first if there are unsaved changes
/// (mirrors `leave_menu_editor`) — a full reload of the Categories cabinet.
fn leave_term_editor(tv: TermsViewCtx) {
    if term_editor_may_leave(tv) {
        open_terms_view(tv);
    }
}

/// The term editor's leave guard, shared by its back button and the nav: an
/// unsaved term asks first. `true` (and the form no longer dirty) means leave.
fn term_editor_may_leave(tv: TermsViewCtx) -> bool {
    if tv.dirty.get() {
        // SF14e: the noun names the taxonomy actually being edited (a Tag
        // form must not say "category").
        let noun = singularize(&taxonomy_label(
            &tv.terms.taxonomies.get(),
            &tv.edit_taxonomy.get(),
        ));
        let noun = if noun.is_empty() {
            "item".to_owned()
        } else {
            noun
        };
        if !confirm(&format!(
            "Leave without saving? Your changes to this {noun} will be lost."
        )) {
            return false;
        }
    }
    tv.dirty.set(false);
    true
}

/// Save the create/edit form. SF11: CREATE derives the slug server-side when
/// the field is empty; EDIT always sends the field's live value — an edit's
/// empty slug means "keep the stored slug" server-side (`update_term`'s own
/// doc comment), so a cleared field would silently NOT do what it visually
/// shows and is refused client-side instead. SF12: an edit echoes the loaded
/// `rev` as `expected_rev`, so a save that lost a race with another session's
/// edit 409s instead of silently reverting it. SF13: a sibling-slug 409 moves
/// focus to the Slug field (a string match on the server's own message text —
/// the only signal a `{ error }` string body gives the client).
fn save_term(tv: TermsViewCtx) {
    if tv.saving.get() {
        return;
    }
    let name = tv.edit_name.get();
    if name.trim().is_empty() {
        tv.notice.set("A name is required.".to_owned());
        return;
    }
    let id = tv.edit_id.get();
    let slug_trimmed = tv.edit_slug.get().trim().to_owned();
    if id.is_some() && slug_trimmed.is_empty() {
        tv.notice.set("A slug is required.".to_owned());
        focus_field(TERM_SLUG_FIELD_ID);
        return;
    }
    let slug_arg = if slug_trimmed.is_empty() {
        None
    } else {
        Some(slug_trimmed)
    };
    let taxonomy = tv.edit_taxonomy.get();
    let description = tv.edit_description.get();
    let parent = tv.edit_parent.get();
    let expected_rev = id.map(|_| tv.edit_rev.get());
    let visit = tv.visit.get();
    tv.notice.set(String::new());
    tv.saving.set(true);
    spawn_local(async move {
        let result = match id {
            Some(id) => {
                api::update_term(
                    id,
                    &name,
                    slug_arg.as_deref(),
                    &description,
                    parent,
                    expected_rev,
                )
                .await
            }
            None => {
                api::create_term(&taxonomy, &name, slug_arg.as_deref(), &description, parent).await
            }
        };
        tv.saving.set(false);
        match result {
            Ok(_) => {
                // `invalidate_vocab` blanks the SAME shared `taxonomies` cache
                // the term screen and the nav read (Q2) — it exists so the
                // post editor's checklist re-fetches on its NEXT open, but
                // the screens showing now need it repopulated right away,
                // not left empty until some unrelated code path happens to
                // call `load_vocab`. `load_vocab` is the one function that
                // refills both `taxonomies` and `hierarchical_terms`
                // together (they share one fetch), so fire it immediately
                // rather than duplicating its fetch.
                invalidate_vocab(tv.terms);
                load_vocab(tv.terms, tv.auth);
                if !tv.on_visit(visit) {
                    // The user left this form while it saved: stay where
                    // they went (refreshing the term list if that's it).
                    refresh_terms_if_showing(tv).await;
                    return;
                }
                tv.dirty.set(false);
                tv.view.set(View::Terms);
                let key = tv.active_taxonomy.get();
                load_term_list(tv, key).await;
                focus_field(TERMS_HEADING_ID);
                tv.toast.set(true);
                TimeoutFuture::new(1600).await;
                tv.toast.set(false);
            }
            Err(api::ApiError::Unauthorized) => tv.auth.session_expired(),
            // A failure for a form the user has since left is dropped: its
            // message would land on an unrelated screen.
            Err(api::ApiError::Message(_)) if !tv.on_visit(visit) => {}
            Err(api::ApiError::Message(e)) => {
                if e.to_lowercase().contains("slug") {
                    focus_field(TERM_SLUG_FIELD_ID);
                }
                tv.notice.set(e);
                // C9/SF10: a re-parent 400/409 must "surface verbatim AND
                // trigger a term-list reload before retry" — without this,
                // the Parent <select>'s option set (and, if the user backs
                // out to Delete instead, the blast-radius child-count/
                // destination text) stays frozen at whatever `tv.list` was
                // when the form opened, through any number of failed
                // retries, silently inviting a re-pick of the same stale
                // (now-invalid) option. Stays ON TermEditor — never the
                // success path's `view.set(View::Terms)` navigation — a
                // background reload of the SAME taxonomy's list.
                let key = tv.edit_taxonomy.get();
                load_term_list(tv, key).await;
            }
        }
    });
}

/// Delete one term (SF9): a native `confirm()` naming the REAL blast radius —
/// its direct children's new parent (WP's own `wp_delete_term` re-homing: they
/// move under the deleted term's OWN parent, or become top-level; there is no
/// "Uncategorized" fallback here) and that posts in it lose the category
/// outright (never re-assigned — this codebase has nowhere to re-home them
/// to). The server re-checks the same per-sibling-slug/archive-path invariants
/// a re-parent would and 409s (naming the offending child) rather than
/// silently breaking them; that message is surfaced verbatim (SF13).
/// Review C8/C11: the delete-confirm dialog's label and "moves to X" text must
/// describe the term's ACTUAL STORED name/parent — `list` (already loaded,
/// authoritative) — never a live, possibly-unsaved form signal. The server's
/// own re-home logic reads the term's real DB-stored parent, completely
/// unaffected by any unsaved client-side edit, so building the confirm text
/// from the live signal can make the dialog and the server's real action name
/// two different destinations for the exact same delete. Pulled out as a pure
/// function (a Vec lookup, no signals) so this exact resolution rule is
/// directly unit-testable without a DOM/`confirm()` harness. Falls back to the
/// live values ONLY if the term has somehow fallen out of the loaded list (a
/// stale-list edge case, not the normal path) — there is no other
/// authoritative source then, and showing something is better than a blank.
fn resolve_delete_term_identity(
    id: u64,
    list: &[api::TermDto],
    live_name: String,
    live_parent: Option<u64>,
) -> (String, Option<u64>) {
    match list.iter().find(|t| t.id == id) {
        Some(stored) => (stored.name.clone(), stored.parent),
        None => (live_name, live_parent),
    }
}

fn delete_term_clicked(tv: TermsViewCtx) {
    if tv.saving.get() {
        return;
    }
    let Some(id) = tv.edit_id.get() else {
        return;
    };
    let list = tv.list.get();
    // Review C8/C11 (one root cause): the confirm dialog's label AND its
    // "moves to X" destination must reflect the term's ACTUAL STORED
    // name/parent, never the LIVE `tv.edit_name`/`tv.edit_parent` form
    // signals an unsaved in-progress edit (change Parent, then click Delete
    // instead of Save) would otherwise leak in — the server re-homes
    // children to the term's REAL stored parent regardless, so a confirm
    // built from the dirty edit would promise a destination the delete
    // won't actually honor. See `resolve_delete_term_identity`'s own doc.
    let (name, parent) =
        resolve_delete_term_identity(id, &list, tv.edit_name.get(), tv.edit_parent.get());
    // SF14e: name the taxonomy actually being deleted — a Tag's confirm must
    // not say "category". The taxonomy's OWN `label` is already its natural
    // plural (WP convention — "Categories"/"Tags"), so the plural noun is
    // just that lowercased; only the singular needs `singularize`.
    let tax_label = taxonomy_label(&tv.terms.taxonomies.get(), &tv.edit_taxonomy.get());
    let noun_singular = {
        let s = singularize(&tax_label);
        if s.is_empty() { "item".to_owned() } else { s }
    };
    let noun_plural = {
        let p = tax_label.to_lowercase();
        if p.is_empty() { "items".to_owned() } else { p }
    };
    let child_count = list.iter().filter(|t| t.parent == Some(id)).count();
    let label = if name.trim().is_empty() {
        format!("this {noun_singular}")
    } else {
        format!("\u{201c}{name}\u{201d}")
    };
    let mut msg = format!("Delete {label}?");
    if child_count > 0 {
        let word = if child_count == 1 {
            noun_singular.clone()
        } else {
            noun_plural.clone()
        };
        let verb = if child_count == 1 { "moves" } else { "move" };
        let dest = match parent {
            Some(pid) => list
                .iter()
                .find(|t| t.id == pid)
                .map(|t| format!("\u{201c}{}\u{201d}", t.name))
                .unwrap_or_else(|| "its parent".to_owned()),
            None => "the top level".to_owned(),
        };
        msg.push_str(&format!(
            " Its {child_count} child {word} {verb} to {dest}."
        ));
    }
    msg.push_str(&format!(
        " Posts in it lose this {noun_singular} (they will not be re-assigned)."
    ));
    if !confirm(&msg) {
        return;
    }
    let visit = tv.visit.get();
    tv.notice.set(String::new());
    tv.saving.set(true);
    spawn_local(async move {
        match api::delete_term(id).await {
            Ok(()) => {
                tv.saving.set(false);
                // B10(a): purge the deleted id from the SHARED assignment
                // state — `terms.selected_ids`/`sidecar` is the SAME
                // `TermsCtx` the post editor's own checklist/chips read
                // (there is one app-wide `terms`, not a per-view copy), so a
                // post left open with this term checked before navigating
                // here must come back with it UNCHECKED, not merely absent
                // from a reloaded vocabulary — otherwise the next Save
                // still sends the now-nonexistent id and hard-400s (the
                // exact failure `missing_term_id`'s B10(b) path recovers
                // from reactively; this is the SAME cleanup, done proactively
                // since we already know the id here).
                tv.terms.selected_ids.update(|s| {
                    s.remove(&id);
                });
                tv.terms.sidecar.update(|m| {
                    m.remove(&id);
                });
                tv.terms.terms_gen.update(|g| *g += 1);
                // See the identical comment in `save_term` — `invalidate_vocab`
                // blanks the SAME `taxonomies` cache the term screen and the
                // nav read, so refill it right away via `load_vocab`.
                invalidate_vocab(tv.terms);
                load_vocab(tv.terms, tv.auth);
                if !tv.on_visit(visit) {
                    // Left while deleting (see `save_term`).
                    refresh_terms_if_showing(tv).await;
                    return;
                }
                tv.dirty.set(false);
                tv.view.set(View::Terms);
                let key = tv.active_taxonomy.get();
                load_term_list(tv, key).await;
                focus_field(TERMS_HEADING_ID);
                tv.toast.set(true);
                TimeoutFuture::new(1600).await;
                tv.toast.set(false);
            }
            Err(api::ApiError::Unauthorized) => {
                tv.saving.set(false);
                tv.auth.session_expired();
            }
            Err(api::ApiError::Message(e)) => {
                tv.saving.set(false);
                if tv.on_visit(visit) {
                    tv.notice.set(e);
                }
            }
        }
    });
}

/// After a term save/delete whose form the user has left: if they are on the
/// term list, reload it (the change may show there); anywhere else, leave
/// the screen alone.
async fn refresh_terms_if_showing(tv: TermsViewCtx) {
    if tv.view.get() == View::Terms {
        let key = tv.active_taxonomy.get();
        load_term_list(tv, key).await;
    }
}

// ============================================================================
// Nav-menu editor — components, navigation/save helpers, and the pure tree ops.
// ============================================================================

/// Whether this user's role is Editor+ — grants BOTH `ManageMenus` and `ManageTerms`
/// (identical role sets server-side, ferropress_core::role), so Menus and Categories
/// share this ONE predicate rather than two role-string lists that could drift (Inc-3
/// design ruling Q1). A role-string check like [`is_admin`] — a display hint only;
/// the server enforces the capability authoritatively, so a stale/edge role just sees
/// a nav button that 403s.
fn is_editor_plus(user: &Option<UserDto>) -> bool {
    matches!(
        user.as_ref().map(|u| u.role.as_str()),
        Some("editor") | Some("administrator")
    )
}

// ── one location-assignment row (a Select of menus) ───────────────────────────

/// One theme-location row in the Locations panel: a rinch `Select` of every menu
/// (plus "none", plus an out-of-vocab "(current)" fallback for a stranded binding, see
/// [`select_options::location_options`]). Its own component so the option build is
/// per-row. On change it assigns and RELOADS the locations list as the source of
/// truth; the control's value reads that list, so a failed assign reverts it.
#[component]
fn MenuLocationView(row: api::MenuLocationRow, lc: LocCtx) -> NodeHandle {
    let loc = row.location.clone();
    let options = select_options::location_options(&lc.list.get(), row.menu.as_ref());
    let bound_value = {
        let loc = row.location.clone();
        move || {
            let bound = lc
                .locations
                .get()
                .iter()
                .find(|r| r.location == loc)
                .and_then(|r| r.menu.as_ref().map(|m| m.id));
            select_options::opt_value(bound)
        }
    };

    let row_class = if row.declared {
        "setrow"
    } else {
        "setrow setrow--stranded"
    };
    let declared = row.declared;
    let label_text = if row.label.is_empty() {
        row.location.clone()
    } else {
        row.label.clone()
    };
    // The control's own (visually hidden) label: the row label, plus the stranded
    // note the visible label shows beneath it.
    let field_label = if declared {
        label_text.clone()
    } else {
        format!("{label_text} (theme no longer declares this)")
    };
    rsx! {
        div { class: row_class,
            div { class: "setrow__label", aria-hidden: "true",
                {label_text}
                if !declared {
                    small { "theme no longer declares this" }
                }
            }
            div { class: "setrow__control",
                Select {
                    label: field_label,
                    placeholder: select_options::empty_label(&options),
                    data: options,
                    value_fn: bound_value,
                    onchange: move |v: String| assign_menu_location(lc, &loc, select_options::opt_id(&v)),
                }
            }
        }
    }
}

// ── the insert-between drop gap ─────────────────────────────────────────────────

/// The thin drop zone rendered BEFORE each row — dropping a dragged subtree here re-inserts it as
/// a sibling at that position ([`DropDest::Before`]). A `#[component]` (not inline `for`-body
/// markup) so it can hold its own Copy `cid_sig` for the reactive highlight closure (which is
/// re-created each effect run and so must capture only Copy). It is the FIRST child of the
/// per-row `for` body and carries the for-item `key` (so the gap + its row reconcile as one unit
/// and move together); the drop/hover handlers are stored once, so they may capture the non-Copy
/// cid clones by move.
#[component]
fn DropGap(
    cid: String,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    saving: Signal<bool>,
    drag: DragContext<String>,
    drop_hint: Signal<String>,
) -> NodeHandle {
    let cid_sig = Signal::new(cid.clone());
    let (c_drop, c_enter, c_leave) = (cid.clone(), cid.clone(), cid.clone());
    rsx! {
        li {
            class: {move || if drop_hint.get() == format!("gap:{}", cid_sig.get()) { "dropgap is-hint" } else { "dropgap" }},
            ondragenter: move || drop_hint.set(format!("gap:{c_enter}")),
            ondragleave: move || { if drop_hint.get() == format!("gap:{c_leave}") { drop_hint.set(String::new()); } },
            ondrop: move || apply_drop(saving, tree, dirty, drag, drop_hint, DropDest::Before(c_drop.clone())),
        }
    }
}

// ── one tree row ──────────────────────────────────────────────────────────────

/// One menu-item row in the editor tree. A `#[component]` (not inline `for`-body markup)
/// so the row's one-shot setup — the target descriptor, a `match` on its kind — runs in
/// plain Rust once. Its `depth`,
/// indent, and reorder-button enabled state are read REACTIVELY from the live tree signal
/// (an indent/outdent or reorder does not rebuild a keyed row: `MenuRow`'s `PartialEq`
/// excludes `depth`), and its label/URL/new-tab bind to this
/// row's own [`RowEdit`] signals so a keystroke touches only its own input.
#[component]
fn MenuRowView(
    cid: String,
    kind: RowKind,
    resolved: Option<api::ResolvedTarget>,
    edits: Signal<HashMap<String, RowEdit>>,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    /// True while a save is in flight — every mutation handler no-ops so a concurrent edit
    /// can't be silently clobbered by the post-save re-seed (must-fix B2).
    saving: Signal<bool>,
    /// Drag-and-drop: this row's grip is the drag SOURCE (sets `drag`); the whole row is a
    /// nest-drop TARGET ([`DropDest::Into`]). `drop_hint` drives the reactive drop highlight.
    drag: DragContext<String>,
    drop_hint: Signal<String>,
) -> NodeHandle {
    // This row's per-row edit signals (created at add/load; the invariant is that every
    // cid in the tree has one). A defensive empty row if somehow absent — never hit.
    let Some(edit) = edits.get().get(&cid).copied() else {
        return rsx! { li { class: "menurow" } };
    };
    let is_custom = matches!(kind, RowKind::Custom);
    let kind_word = kind_display_word(&kind, &resolved);
    let kind_tag = kind_tag_class(&kind);
    let title = resolved
        .as_ref()
        .map(|r| r.title.clone())
        .unwrap_or_default();
    let resolved_href = resolved.as_ref().and_then(|r| r.href.clone());
    let placeholder = if title.is_empty() {
        "Label".to_owned()
    } else {
        title.clone()
    };

    // The descriptor right of the kind tag: a live URL input for a Custom item, else the
    // static resolved title. Built ONCE (kind can't change without remove+re-add).
    let detail_node = if is_custom {
        // Plain inputs here and for the label below: in-row edits named by
        // `aria-label`, with no visible label or field chrome (`TextInput` always
        // renders its own visible label).
        rsx! {
            input {
                class: "menurow__urlinput",
                value: {move || edit.url.get()},
                placeholder: "/path",
                aria-label: "Custom link URL",
                oninput: move |v: String| { if saving.get() { return; } edit.url.set(v); dirty.set(true); },
            }
        }
    } else {
        let t = title.clone();
        rsx! { span { {t} } }
    };
    // Whether/where this item resolves — the "won't render" signal (href: None).
    let href_node = if is_custom {
        rsx! {
            span {
                class: {move || if edit.url.get().trim().is_empty() { "menurow__warn" } else { "menurow__href" }},
                {move || {
                    let u = edit.url.get();
                    if u.trim().is_empty() { "\u{2192} needs a URL".to_owned() }
                    else { format!("\u{2192} {}", u.trim()) }
                }}
            }
        }
    } else {
        match resolved_href {
            Some(h) => rsx! { span { class: "menurow__href", {format!("\u{2192} {h}")} } },
            None => {
                rsx! { span { class: "menurow__warn", "\u{2192} won\u{2019}t render (unpublished / unlinkable)" } }
            }
        }
    };

    // The reorder/remove button aria-labels — pre-formatted (the rsx macro wraps each
    // attribute value in its own closure, so a shared `name` would be moved five times).
    // Name the item by its current label, else its resolved title, else the cid — a Custom
    // item has no resolved title, so its label is the meaningful name.
    let name = {
        let label = edit.label.get();
        if !label.is_empty() {
            label
        } else if !title.is_empty() {
            title.clone()
        } else {
            cid.clone()
        }
    };
    let aria_up = format!("Move {name} up");
    let aria_down = format!("Move {name} down");
    let aria_out = format!("Outdent {name}");
    let aria_in = format!("Indent {name}");
    let aria_rm = format!("Remove {name}");
    // A Copy handle to this row's (constant) cid: the reactive class/style closures are
    // RE-CREATED on each effect run, so they must capture only Copy values — capturing the
    // non-Copy `cid` by move would move it out of the effect repeatedly. The onclick
    // handlers are stored once, so they keep plain per-handler clones.
    let cid_sig = Signal::new(cid.clone());
    let (c_up, c_down, c_out, c_in, c_rm) = (
        cid.clone(),
        cid.clone(),
        cid.clone(),
        cid.clone(),
        cid.clone(),
    );
    // Clones for the drag grip (source) + the row's nest-drop (Into) handlers — stored once, so
    // capturing the non-Copy cid by move is fine.
    let (c_grip, c_into_drop, c_into_enter, c_into_leave) =
        (cid.clone(), cid.clone(), cid.clone(), cid.clone());

    rsx! {
        li {
            // Depth indent + the drag-source dim + the nest-drop highlight, all reactive (a keyed
            // row isn't rebuilt on a tree/hint change; depth is excluded from `MenuRow`'s PartialEq).
            class: {move || {
                let c = cid_sig.get();
                let mut s = if row_depth(&tree.get(), &c) > 0 { "menurow is-child".to_owned() } else { "menurow".to_owned() };
                if drag.get().as_deref() == Some(c.as_str()) { s.push_str(" is-dragging"); }
                if drop_hint.get() == format!("into:{c}") { s.push_str(" is-droptarget"); }
                s
            }},
            style: {move || format!("margin-left:{}rem", (row_depth(&tree.get(), &cid_sig.get()) as f32) * 1.5)},
            // The whole row is a nest-drop target (drop → make the dragged subtree its last child).
            ondragenter: move || drop_hint.set(format!("into:{c_into_enter}")),
            ondragleave: move || { if drop_hint.get() == format!("into:{c_into_leave}") { drop_hint.set(String::new()); } },
            ondrop: move || apply_drop(saving, tree, dirty, drag, drop_hint, DropDest::Into(c_into_drop.clone())),
            span { class: "menurow__reorder",
                span {
                    class: "menurow__grip", draggable: "true",
                    aria-hidden: "true", title: "Drag to reorder or nest",
                    ondragstart: move || drag.set(c_grip.clone()),
                    ondragend: move || { drag.clear(); drop_hint.set(String::new()); },
                    "\u{283F}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_move_up))},
                    aria-label: aria_up, title: "Move up",
                    onclick: move || apply_op(saving, tree, dirty, &c_up, can_move_up, move_up),
                    "\u{2191}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_move_down))},
                    aria-label: aria_down, title: "Move down",
                    onclick: move || apply_op(saving, tree, dirty, &c_down, can_move_down, move_down),
                    "\u{2193}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_outdent))},
                    aria-label: aria_out, title: "Outdent",
                    onclick: move || apply_op(saving, tree, dirty, &c_out, can_outdent, outdent),
                    "\u{21E4}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_indent))},
                    aria-label: aria_in, title: "Indent",
                    onclick: move || apply_op(saving, tree, dirty, &c_in, can_indent, indent),
                    "\u{21E5}"
                }
            }
            span { class: "menurow__body",
                input {
                    class: "menurow__labelinput",
                    value: {move || edit.label.get()},
                    placeholder: placeholder,
                    aria-label: "Menu item label",
                    oninput: move |v: String| { if saving.get() { return; } edit.label.set(v); dirty.set(true); },
                }
                span { class: "menurow__meta",
                    span { class: kind_tag, {kind_word} }
                    {detail_node}
                    {href_node}
                }
            }
            span { class: "menurow__actions",
                Switch {
                    label: "new tab", class: "menurow__newtab",
                    "title": "Open in a new tab",
                    checked_fn: move || edit.new_tab.get(),
                    onchange: move || { if saving.get() { return; } edit.new_tab.update(|on| *on = !*on); dirty.set(true); },
                }
                button {
                    r#type: "button", class: "xbtn",
                    aria-label: aria_rm, title: "Remove",
                    onclick: move || remove_row(saving, tree, edits, dirty, &c_rm),
                    "\u{2715}"
                }
            }
        }
    }
}

// ── navigation / load ─────────────────────────────────────────────────────────

/// Switch to the Menus cabinet and (re)load the menu list, THEN the location assignments.
/// The order is load-bearing: each location `<select>`'s options are the menu list, and a
/// `MenuLocationView` reads that list once when it is built (on a `locations` change). So
/// the list must be populated BEFORE `locations` is set — otherwise the selects render
/// with no menu options. Clearing `locations` first guarantees the rebuild re-fires.
fn open_menus(menu: MenuCtx) {
    menu.notice.set(String::new());
    menu.view.set(View::Menus);
    menu.list_state.set(Load::Loading);
    menu.locations.set(Vec::new());
    spawn_local(async move {
        match api::list_menus().await {
            Ok(v) => {
                menu.list.set(v);
                menu.list_state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => {
                menu.auth.session_expired();
                return;
            }
            Err(api::ApiError::Message(_)) => menu.list_state.set(Load::Error),
        }
        // List is populated (or errored) — now the selects can offer the menus.
        match api::list_menu_locations().await {
            Ok(v) => menu.locations.set(v),
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

/// Fetch the location assignments (the source of truth for the Locations `<select>`s).
fn reload_menu_locations(lc: LocCtx) {
    spawn_local(async move {
        match api::list_menu_locations().await {
            // Clear THEN set so the keyed `for` genuinely rebuilds each `MenuLocationView`
            // (its `<select>` `selected` flags are built once, non-reactively). Without the
            // clear, a reload whose data is PartialEq-equal to the current rows (e.g. a
            // FAILED assign, where the binding is unchanged) would be a no-op — leaving the
            // native `<select>` still showing the user's rejected pick (must-fix F3).
            Ok(v) => {
                lc.locations.set(Vec::new());
                lc.locations.set(v);
            }
            Err(api::ApiError::Unauthorized) => lc.auth.session_expired(),
            // A failed locations fetch leaves the panel stale rather than blanking it.
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

/// Open one menu in the editor: reset the editing state, fetch it, and seed the tree +
/// per-row signals from the response.
fn open_menu_editor(id: u64, menu: MenuCtx) {
    menu.notice.set(String::new());
    menu.edit_id.set(Some(id));
    menu.load.set(Load::Loading);
    menu.dirty.set(false);
    menu.tree.set(Vec::new());
    menu.edits.set(HashMap::new());
    menu.name.set(String::new());
    menu.slug.set(String::new());
    let visit = menu.begin_visit();
    menu.view.set(View::MenuEditor);
    spawn_local(async move {
        let result = api::get_menu(id).await;
        // Left (or opened another menu) while it loaded: not ours to seed.
        if !menu.on_visit(visit) && !matches!(result, Err(api::ApiError::Unauthorized)) {
            return;
        }
        match result {
            Ok(detail) => {
                menu.name.set(detail.name.clone());
                menu.slug.set(detail.slug.clone());
                seed_tree_from_detail(menu, detail);
                menu.dirty.set(false);
                menu.load.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                menu.notice.set(e);
                menu.load.set(Load::Error);
            }
        }
    });
}

/// Leave the editor for the Menus list — guarded by an unsaved-changes confirm.
fn leave_menu_editor(menu: MenuCtx) {
    if menu_editor_may_leave(menu) {
        open_menus(menu);
    }
}

/// The menu editor's leave guard, shared by its back button and the nav: an
/// unsaved menu asks first. `true` (and the menu no longer dirty) means leave.
fn menu_editor_may_leave(menu: MenuCtx) -> bool {
    if menu.dirty.get() && !confirm("Leave without saving? Your changes to this menu will be lost.")
    {
        return false;
    }
    menu.dirty.set(false);
    true
}

/// Rebuild the tree structure + per-row edit signals from a loaded/saved [`api::MenuDetail`].
fn seed_tree_from_detail(menu: MenuCtx, detail: api::MenuDetail) {
    // Keep the authoritative id from the response (a load/save always echoes it).
    menu.edit_id.set(Some(detail.id));
    // Seed the auto-add flag from the authoritative response — the SINGLE source, so a load and a
    // post-save re-seed both reflect exactly what the server persisted (never a duplicated set).
    menu.auto_add.set(detail.auto_add_pages);
    // Reuse the currently-mounted rows' signals for cids that survive (a re-seed after
    // save), so a still-mounted MenuRowView's inputs keep binding to live cells (see
    // `push_subtree`). On a fresh open the current map is empty, so all are new.
    let prev = menu.edits.get();
    let (rows, edits) = menu.in_state_owner(|| build_rows(&detail.items, &prev));
    menu.edits.set(edits);
    menu.tree.set(rows);
    // New-item cids ("n{k}") restart from 0 — every loaded cid is a numeric server id,
    // so "n0" can't collide.
    menu.next_cid.set(0);
}

// ── save / delete ─────────────────────────────────────────────────────────────

/// Persist the menu: validate custom URLs, rename the menu, then reconcile its whole
/// item forest. Re-seeds the editor from the authoritative save response (new ids +
/// fresh resolved display) and clears the dirty flag. Gated on a clean load (must-fix M1).
fn save_menu(menu: MenuCtx) {
    if menu.saving.get() {
        return;
    }
    // M1: never derive a forest from anything but a cleanly-loaded menu.
    let Some(id) = menu.edit_id.get() else {
        return;
    };
    if !matches!(menu.load.get(), Load::Ready) {
        return;
    }

    let tree = menu.tree.get();
    let edits = menu.edits.get();
    // Validate every Custom URL client-side (distinct whitespace vs scheme messages).
    for r in &tree {
        if matches!(r.kind, RowKind::Custom)
            && let Some(e) = edits.get(&r.cid)
            && let Err(msg) = validate_custom_url(&e.url.get())
        {
            let label = e.label.get();
            let which = if label.is_empty() {
                "a custom link".to_owned()
            } else {
                format!("\u{201c}{label}\u{201d}")
            };
            menu.notice.set(format!("{which}: {msg}"));
            return;
        }
    }
    let forest = rows_to_forest(&tree, &edits);
    // Guard an accidental empty save (a desired-state PUT would clear every item).
    if forest.is_empty()
        && !confirm(
            "Save this menu with no items? Any location using it falls back to the theme default.",
        )
    {
        return;
    }

    menu.notice.set(String::new());
    menu.saving.set(true);
    let name = menu.name.get();
    let slug = menu.slug.get();
    let auto_add = menu.auto_add.get();
    // The save itself completes whatever the user does next; only its effect
    // on the editor is limited to this visit.
    let visit = menu.visit.get();
    spawn_local(async move {
        // Rename first (so a slug/name/auto-add edit persists even if the item PUT later fails).
        match api::update_menu(id, &name, Some(&slug), Some(auto_add)).await {
            Ok(m) => {
                if menu.on_visit(visit) {
                    menu.name.set(m.name);
                    menu.slug.set(m.slug);
                }
            }
            Err(api::ApiError::Unauthorized) => {
                menu.saving.set(false);
                menu.auth.session_expired();
                return;
            }
            Err(api::ApiError::Message(e)) => {
                menu.saving.set(false);
                if menu.on_visit(visit) {
                    menu.notice.set(e);
                }
                return;
            }
        }
        let result = api::save_menu_items(id, &forest).await;
        if !menu.on_visit(visit) && !matches!(result, Err(api::ApiError::Unauthorized)) {
            // Left while it saved: the save stands; the editor showing now
            // (if any) is another visit's, never reseeded from this one.
            menu.saving.set(false);
            return;
        }
        match result {
            Ok(detail) => {
                menu.name.set(detail.name.clone());
                menu.slug.set(detail.slug.clone());
                seed_tree_from_detail(menu, detail);
                menu.dirty.set(false);
                menu.saving.set(false);
                menu.toast.set(true);
                TimeoutFuture::new(1600).await;
                menu.toast.set(false);
            }
            Err(api::ApiError::Unauthorized) => {
                menu.saving.set(false);
                menu.auth.session_expired();
            }
            Err(api::ApiError::Message(e)) => {
                menu.saving.set(false);
                menu.notice.set(e);
            }
        }
    });
}

/// Delete the open menu (after a confirm that names any bound locations), then return to
/// the Menus list.
fn delete_menu_clicked(menu: MenuCtx) {
    if menu.saving.get() {
        return;
    }
    let Some(id) = menu.edit_id.get() else {
        return;
    };
    let name = menu.name.get();
    // Name the locations this menu is bound to, so the author knows the nav there breaks.
    let bound: Vec<String> = menu
        .locations
        .get()
        .iter()
        .filter(|l| l.menu.as_ref().map(|m| m.id) == Some(id))
        .map(|l| {
            if l.label.is_empty() {
                l.location.clone()
            } else {
                l.label.clone()
            }
        })
        .collect();
    let label = if name.is_empty() {
        "this menu".to_owned()
    } else {
        format!("\u{201c}{name}\u{201d}")
    };
    let msg = if bound.is_empty() {
        format!("Delete {label}? This can\u{2019}t be undone.")
    } else {
        format!(
            "Delete {label}? It is shown in {} \u{2014} the nav there will fall back to the theme default.",
            bound.join(", ")
        )
    };
    if !confirm(&msg) {
        return;
    }
    menu.notice.set(String::new());
    let visit = menu.visit.get();
    spawn_local(async move {
        match api::delete_menu(id).await {
            Ok(()) if menu.on_visit(visit) => {
                menu.dirty.set(false);
                open_menus(menu);
            }
            // Left while it deleted: refresh the Menus list if that's where
            // the user went (it may still list the menu), else stay put.
            Ok(()) => {
                if menu.view.get() == View::Menus {
                    open_menus(menu);
                }
            }
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                if menu.on_visit(visit) {
                    menu.notice.set(e);
                }
            }
        }
    });
}

// ── the add-item picker ───────────────────────────────────────────────────────

/// Open the add-item picker and load the candidate targets. `terms` (S4) is the
/// SAME shared taxonomy vocabulary Inc-3's post editor/View::Terms already
/// read — needed here to tell a hierarchical taxonomy's candidates (the
/// Categories tab) from a flat one's (Tags) by the taxonomy's OWN
/// `hierarchical` flag, never by hardcoding "category"/"tag" as magic key
/// strings. `load_vocab` is idempotent (Q2's guard), so this is a no-op on
/// every open AFTER the first — but the picker is reachable straight from
/// View::MenuEditor, which never itself calls `load_vocab` (unlike
/// `open_post`/`open_posts_list`), so a menu-only session opening the picker
/// before ever visiting Posts still gets the vocabulary it needs.
fn open_picker(menu: MenuCtx, terms: TermsCtx) {
    if menu.saving.get() {
        return;
    }
    menu.picker_err.set(String::new());
    menu.picker_query.set(String::new());
    menu.picker_selected.set(Vec::new());
    menu.picker_open.set(true);
    load_vocab(terms, menu.auth);
    reload_candidates(menu);
    focus_first_modal_input();
}

/// Close the add-item picker, restoring focus to the opener (the "+ Add item" button) so a
/// keyboard user isn't stranded on `document.body` (F7). Clears any pending bulk selection.
fn close_picker(menu: MenuCtx) {
    menu.picker_selected.set(Vec::new());
    menu.picker_open.set(false);
    focus_add_item_button();
}

/// Switch the picker tab, clearing the bulk selection so a Pages selection can't leak into Posts.
fn switch_picker_tab(menu: MenuCtx, tab: PickerTab) {
    menu.picker_tab.set(tab);
    menu.picker_selected.set(Vec::new());
}

/// Fetch the link candidates for the current search query. Guards against out-of-order
/// responses: each call bumps a generation and drops its writeback if a newer search has
/// started meanwhile (so a slow "a" can't overwrite a later "ab").
fn reload_candidates(menu: MenuCtx) {
    menu.candidates_state.set(Load::Loading);
    menu.candidates_gen.update(|g| *g += 1);
    let generation = menu.candidates_gen.get();
    let q = menu.picker_query.get();
    spawn_local(async move {
        let result = api::list_link_candidates(Some(&q)).await;
        // A newer search superseded this one — drop the stale response.
        if menu.candidates_gen.get() != generation {
            return;
        }
        match result {
            Ok(c) => {
                menu.candidates.set(c);
                menu.candidates_state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(_)) => menu.candidates_state.set(Load::Error),
        }
    });
}

/// The [`RowKind`] a link candidate implies — an EXHAUSTIVE match over the
/// server's `kind` string (S4: replaces an `if cand.kind == "page" {Page}
/// else {Post}` that silently defaulted every OTHER value, including a
/// genuinely unknown one, to Post). An unrecognized kind is logged and
/// skipped (`None`) — NEVER defaulted to any concrete kind, since guessing
/// wrong here would let the wrong target land in the menu tree silently.
fn candidate_kind(cand: &api::LinkCandidate) -> Option<RowKind> {
    let result = candidate_kind_of(&cand.kind, cand.id);
    if result.is_none() {
        web_sys::console::error_1(
            &format!(
                "link-candidate: unknown kind {:?} (id={}) — skipped, never defaulted to Post",
                cand.kind, cand.id
            )
            .into(),
        );
    }
    result
}

/// The pure decision `candidate_kind` wraps with the log-on-unknown side
/// effect — split out so it's directly unit-testable (`web_sys::console`
/// aborts on a native, non-wasm target, which is how this crate's own tests
/// run; the DECISION itself has no such dependency).
fn candidate_kind_of(kind: &str, id: u64) -> Option<RowKind> {
    match kind {
        "page" => Some(RowKind::Page(id)),
        "post" => Some(RowKind::Post(id)),
        "term" => Some(RowKind::Term(id)),
        _ => None,
    }
}

/// Whether `key` names a hierarchical taxonomy, per the SHARED vocabulary
/// (`TermsCtx::taxonomies` — the SAME cache the post editor's checklist and
/// View::Terms already read) — never hardcoded "category"/"tag" strings, so
/// the picker's Categories/Tags split follows whatever the taxonomy's OWN
/// `hierarchical` flag says. An unknown/not-yet-loaded key is conservatively
/// `false` (routes to Tags rather than Categories — a flat listing is the
/// safer default for a taxonomy the picker doesn't yet know about).
fn taxonomy_is_hierarchical(taxonomies: &[api::TaxonomyDto], key: &str) -> bool {
    taxonomies
        .iter()
        .find(|t| t.key == key)
        .is_some_and(|t| t.hierarchical)
}

/// The Categories-tab (`want_hierarchical: true`) or Tags-tab (`false`)
/// candidate slice — `LinkCandidates::terms` filtered by whether each
/// candidate's OWNING taxonomy is hierarchical. A candidate with no
/// `taxonomy` at all (should never happen for `kind == "term"`, but the
/// field is `Option`) is excluded from BOTH tabs rather than guessed into
/// one.
fn term_candidates_for_tab(
    terms_list: &[api::LinkCandidate],
    taxonomies: &[api::TaxonomyDto],
    want_hierarchical: bool,
) -> Vec<api::LinkCandidate> {
    terms_list
        .iter()
        .filter(|c| {
            c.taxonomy
                .as_deref()
                .is_some_and(|key| taxonomy_is_hierarchical(taxonomies, key) == want_hierarchical)
        })
        .cloned()
        .collect()
}

/// Append every checked candidate at the top level in one batch (dedup-guarded against items
/// already in the tree — defensive, since [`CandidateRow`] hides already-added ones), then clear
/// the selection and close the picker. A no-op with nothing selected. `terms` (S4) resolves a
/// Term candidate's taxonomy KEY to its display LABEL for the row's own optimistic sidecar —
/// the NEXT save's re-seed overwrites this with the server's authoritative value regardless, so
/// a not-yet-loaded vocabulary just shows no label for a moment, never a wrong one.
fn add_selected_items(menu: MenuCtx, terms: TermsCtx) {
    let selected = menu.picker_selected.get();
    if selected.is_empty() {
        return;
    }
    let taxonomies = terms.taxonomies.get();
    for cand in selected {
        // An unrecognized kind was already logged by `candidate_kind` itself —
        // dedupe stays KIND-AWARE (an `Option<RowKind>` never collides with a
        // real kind), and there is nothing to add for it.
        let Some(kind) = candidate_kind(&cand) else {
            continue;
        };
        if menu.tree.get().iter().any(|r| r.kind == kind) {
            continue; // already in the menu
        }
        let taxonomy_label = cand
            .taxonomy
            .as_deref()
            .map(|key| taxonomy_label(&taxonomies, key));
        let resolved = Some(api::ResolvedTarget {
            title: cand.title,
            href: Some(cand.href),
            taxonomy_label,
        });
        add_row(menu, kind, resolved, String::new(), String::new());
    }
    close_picker(menu);
}

/// One pickable Post/Page/Term candidate row (every searchable tab). Clicking TOGGLES its
/// checkbox in the bulk `selected` list (the picker stays open); a candidate already in the
/// tree renders as a non-interactive "already in menu" row (dedup at the source, KIND-aware —
/// `candidate_kind`'s `Option` means an unrecognized candidate can never collide with a real
/// one). Its own `#[component]` so the toggle closure can own the non-Copy candidate while the
/// reactive checkbox reads only Copy state. `indent` is a plain inline `padding-left` (the
/// `PageRowVm` idiom) — empty for every tab except Categories, where a child term's `depth`
/// nests it; computed once by the caller, never recomputed here.
#[component]
fn CandidateRow(
    cand: api::LinkCandidate,
    selected: Signal<Vec<api::LinkCandidate>>,
    tree: Signal<Vec<MenuRow>>,
    indent: String,
) -> NodeHandle {
    let id = cand.id;
    let Some(kind) = candidate_kind(&cand) else {
        // Logged by `candidate_kind` already — nothing sane to render.
        return rsx! { div { class: "candidate" } };
    };
    let title = if cand.title.is_empty() {
        cand.href.clone()
    } else {
        cand.title.clone()
    };
    let href = cand.href.clone();
    // Already in the tree? The tree can't change while the picker is open, so a one-shot read.
    if tree.get().iter().any(|r| r.kind == kind) {
        return rsx! {
            div { class: "candidate is-added", style: indent,
                span { class: "candidate__check", "\u{2713}" }
                span { class: "candidate__title", {title} }
                span { class: "candidate__href", "already in menu" }
            }
        };
    }
    // Defensive kind-awareness: `picker_selected` is cleared on every tab
    // switch (B3/SF8 — see `switch_picker_tab`'s own doc comment), so within
    // ONE open tab every candidate already shares the SAME `kind`, and `id`
    // alone happens to be a sufficient key today. Comparing `(id, kind)`
    // together anyway costs nothing and removes the latent hazard outright —
    // a Page and a Term CAN share the same numeric id (different object
    // types), so a future change that ever let selection span kinds would
    // otherwise show one as spuriously "checked" for the other. `cand.kind`
    // (the raw wire string) is the discriminator, not the `RowKind` enum
    // above (a differently-named local here).
    //
    // A NEW rinch gotcha found here (distinct from the documented if/else
    // shared-ancestor one): `create_effect` re-runs its `move` closure on
    // every reactive tick, and the macro desugars a reactive `class:`/text
    // block into an IIFE *inside* that same closure — i.e. `class: {move ||
    // if COND {A} else {B}}` expands to `create_effect(move || { ...
    // &(move || if COND {A} else {B})() ... })`. The INNER `move` there
    // tries to MOVE any non-Copy capture (a `String`) out of the OUTER
    // closure's own environment, on every single tick — which only survives
    // tick #1 (E0507 on tick #2, since it's already gone). `Signal`s and
    // other Copy captures never hit this, because "moving" a Copy value
    // just makes a fresh copy each time. Fix: drop `move` from an IIFE'd
    // inner closure — it's called and discarded synchronously within the
    // outer tick, so it never needs `'static`, and a plain (non-move)
    // closure captures a `String` local by REFERENCE instead, which is
    // freely re-borrowable every tick. `onclick`'s handler is NOT an IIFE
    // (rinch's `register_handler` stores it ONCE via `Rc::new(move || ..)`
    // and calls that SAME instance on every future click), so it genuinely
    // needs `move` + its own owned clone for `'static`.
    let kind_for_class = cand.kind.clone();
    let kind_for_onclick = cand.kind.clone();
    let kind_for_check = cand.kind.clone();
    let cand_toggle = cand.clone();
    rsx! {
        button {
            r#type: "button",
            class: {|| if selected.get().iter().any(|c| c.id == id && c.kind == kind_for_class) { "candidate is-selected" } else { "candidate" }},
            style: indent,
            onclick: move || selected.update(|v| {
                if let Some(pos) = v.iter().position(|c| c.id == id && c.kind == kind_for_onclick) {
                    v.remove(pos);
                } else {
                    v.push(cand_toggle.clone());
                }
            }),
            span { class: "candidate__check", {|| if selected.get().iter().any(|c| c.id == id && c.kind == kind_for_check) { "\u{2611}" } else { "\u{2610}" }} }
            span { class: "candidate__title", {title} }
            span { class: "candidate__href", {href} }
        }
    }
}

/// Validate + append a Custom-link item (an empty label is fine — it falls back to the URL).
fn add_custom_item(menu: MenuCtx) {
    match validate_custom_url(&menu.custom_url.get()) {
        Ok(clean) => {
            add_row(menu, RowKind::Custom, None, menu.custom_label.get(), clean);
            menu.custom_url.set(String::new());
            menu.custom_label.set(String::new());
            menu.picker_err.set(String::new());
            close_picker(menu);
        }
        Err(msg) => menu.picker_err.set(msg),
    }
}

/// Append a new top-level row: create its per-row edit signals, then push the structure.
fn add_row(
    menu: MenuCtx,
    kind: RowKind,
    resolved: Option<api::ResolvedTarget>,
    label: String,
    url: String,
) {
    if menu.saving.get() {
        return;
    }
    let k = menu.next_cid.get();
    menu.next_cid.set(k + 1);
    let cid = format!("n{k}");
    let edit = menu.in_state_owner(|| RowEdit {
        label: Signal::new(label),
        url: Signal::new(url),
        new_tab: Signal::new(false),
    });
    // Insert the edit signals BEFORE pushing the row, so the row's MenuRowView (built when
    // the tree `for` re-fires) finds its entry.
    menu.edits.update(|m| {
        m.insert(cid.clone(), edit);
    });
    menu.tree.update(|t| {
        t.push(MenuRow {
            cid,
            server_id: None,
            depth: 0,
            kind,
            resolved,
        });
    });
    menu.dirty.set(true);
}

/// Assign (or clear) a location's menu, then reload the locations panel — the source of
/// truth, so a failed assign reverts the control instead of lying.
fn assign_menu_location(lc: LocCtx, location: &str, menu_id: Option<u64>) {
    lc.notice.set(String::new());
    let loc = location.to_owned();
    spawn_local(async move {
        match api::assign_location(&loc, menu_id).await {
            Ok(()) => reload_menu_locations(lc),
            Err(api::ApiError::Unauthorized) => lc.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                lc.notice.set(e);
                reload_menu_locations(lc);
            }
        }
    });
}

// ── flat ⇄ forest conversion ───────────────────────────────────────────────────

/// Build the flat-with-depth rows + per-row edit signals from the server's item forest.
/// Groups by `parent_client_id` (preserving Vec order for sibling order), walks pre-order
/// from the roots, and — mirroring serve's `assemble_tree` — PROMOTES any item whose
/// parent is absent from the payload to a root (never drops it, so it can't be silently
/// deleted on the next whole-tree save). A visited set breaks any cycle.
fn build_rows(
    items: &[api::MenuItemNode],
    prev: &HashMap<String, RowEdit>,
) -> (Vec<MenuRow>, HashMap<String, RowEdit>) {
    let present: HashSet<&str> = items.iter().map(|i| i.client_id.as_str()).collect();
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    let mut roots: Vec<usize> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        match &it.parent_client_id {
            Some(p) if present.contains(p.as_str()) => {
                children.entry(p.clone()).or_default().push(idx);
            }
            // A root, OR an orphan whose parent isn't present → promoted to a root.
            _ => roots.push(idx),
        }
    }
    let mut rows: Vec<MenuRow> = Vec::with_capacity(items.len());
    let mut edits: HashMap<String, RowEdit> = HashMap::with_capacity(items.len());
    let mut visited = vec![false; items.len()];
    for &r in &roots {
        push_subtree(
            r,
            0,
            items,
            &children,
            prev,
            &mut rows,
            &mut edits,
            &mut visited,
        );
    }
    // Any item still unvisited is a cycle survivor (its ancestors loop) — surface it as a
    // root so it survives the round-trip rather than vanishing.
    for idx in 0..items.len() {
        if !visited[idx] {
            push_subtree(
                idx,
                0,
                items,
                &children,
                prev,
                &mut rows,
                &mut edits,
                &mut visited,
            );
        }
    }
    (rows, edits)
}

/// Recursive pre-order walk used by [`build_rows`]: emit the row + its edit signals, then
/// recurse into its children (in payload order).
///
/// For a cid that already exists in `prev` (a re-seed after save — the server echoes a kept
/// item's id AS its client_id, so the cid is stable), the EXISTING `RowEdit` signals are
/// REUSED (their values re-set to the authoritative server echo), never re-allocated. This
/// is load-bearing: the keyed tree `for` preserves the DOM of a surviving cid and does NOT
/// re-run its `MenuRowView`, so that row's inputs stay bound to the signals captured at its
/// first build. Allocating fresh signals here would strand those bindings — a subsequent
/// field edit would write the mounted (old) signal while a save reads the new one, silently
/// dropping the edit. Reusing keeps the mounted binding live (and preserves focus/caret).
#[allow(clippy::too_many_arguments)]
fn push_subtree(
    idx: usize,
    depth: u32,
    items: &[api::MenuItemNode],
    children: &HashMap<String, Vec<usize>>,
    prev: &HashMap<String, RowEdit>,
    rows: &mut Vec<MenuRow>,
    edits: &mut HashMap<String, RowEdit>,
    visited: &mut [bool],
) {
    if visited[idx] {
        return;
    }
    visited[idx] = true;
    let it = &items[idx];
    let url = match &it.target {
        LinkTarget::Custom { url } => url.clone(),
        _ => String::new(),
    };
    let edit = match prev.get(&it.client_id) {
        // Reuse the mounted row's signals, re-seeding them to the server's authoritative
        // values (idempotent right after a save; reflects any server normalization).
        Some(e) => {
            e.label.set(it.label.clone());
            e.url.set(url);
            e.new_tab.set(it.new_tab);
            *e
        }
        None => RowEdit {
            label: Signal::new(it.label.clone()),
            url: Signal::new(url),
            new_tab: Signal::new(it.new_tab),
        },
    };
    edits.insert(it.client_id.clone(), edit);
    rows.push(MenuRow {
        cid: it.client_id.clone(),
        server_id: it.id,
        depth,
        kind: kind_of(&it.target),
        resolved: it.resolved.clone(),
    });
    if let Some(kids) = children.get(&it.client_id) {
        for &k in kids {
            push_subtree(k, depth + 1, items, children, prev, rows, edits, visited);
        }
    }
}

/// Flatten the tree + per-row edits back into the whole-tree PUT forest. Each row's parent
/// is the nearest preceding row at `depth - 1` (the flat-invariant parent); item order is
/// left to the server (it renumbers from the payload order).
fn rows_to_forest(tree: &[MenuRow], edits: &HashMap<String, RowEdit>) -> Vec<api::MenuItemNode> {
    tree.iter()
        .enumerate()
        .map(|(i, r)| {
            let parent_client_id = if r.depth == 0 {
                None
            } else {
                tree[..i]
                    .iter()
                    .rev()
                    .find(|p| p.depth == r.depth - 1)
                    .map(|p| p.cid.clone())
            };
            let e = edits.get(&r.cid);
            let label = e.map(|e| e.label.get()).unwrap_or_default();
            let new_tab = e.map(|e| e.new_tab.get()).unwrap_or(false);
            let target = match &r.kind {
                RowKind::Post(id) => LinkTarget::Post { id: *id },
                RowKind::Page(id) => LinkTarget::Page { id: *id },
                RowKind::Term(id) => LinkTarget::Term { id: *id },
                RowKind::Custom => LinkTarget::Custom {
                    url: e.map(|e| e.url.get()).unwrap_or_default(),
                },
            };
            api::MenuItemNode {
                id: r.server_id,
                client_id: r.cid.clone(),
                parent_client_id,
                label,
                target,
                new_tab,
                resolved: None,
            }
        })
        .collect()
}

// ── pure tree ops (validated by the HTML-first mockup's fuzz test) ─────────────

/// The index of the row with `cid`, if present.
fn index_of(tree: &[MenuRow], cid: &str) -> Option<usize> {
    tree.iter().position(|r| r.cid == cid)
}

/// The live depth of the row with `cid` (0 if absent).
fn row_depth(tree: &[MenuRow], cid: &str) -> u32 {
    tree.iter()
        .find(|r| r.cid == cid)
        .map(|r| r.depth)
        .unwrap_or(0)
}

/// The end (exclusive) of the subtree rooted at `i`: the first later row at depth ≤ `i`'s.
fn subtree_end(tree: &[MenuRow], i: usize) -> usize {
    let d = tree[i].depth;
    let mut k = i + 1;
    while k < tree.len() && tree[k].depth > d {
        k += 1;
    }
    k
}

/// The previous SIBLING of `i` (nearest earlier row at the same depth before any shallower
/// one), or `None` when `i` is the first child / first top-level row.
fn prev_sibling(tree: &[MenuRow], i: usize) -> Option<usize> {
    let d = tree[i].depth;
    for j in (0..i).rev() {
        if tree[j].depth < d {
            return None;
        }
        if tree[j].depth == d {
            return Some(j);
        }
    }
    None
}

/// The next SIBLING of `i`, or `None` when `i` is the last in its sibling group.
fn next_sibling(tree: &[MenuRow], i: usize) -> Option<usize> {
    let d = tree[i].depth;
    let k = subtree_end(tree, i);
    if k < tree.len() && tree[k].depth == d {
        Some(k)
    } else {
        None
    }
}

/// The maximum depth within `[i, k)`.
fn max_depth_in(tree: &[MenuRow], i: usize, k: usize) -> u32 {
    tree[i..k].iter().map(|r| r.depth).max().unwrap_or(0)
}

fn can_move_up(tree: &[MenuRow], i: usize) -> bool {
    prev_sibling(tree, i).is_some()
}
fn can_move_down(tree: &[MenuRow], i: usize) -> bool {
    next_sibling(tree, i).is_some()
}
fn can_indent(tree: &[MenuRow], i: usize) -> bool {
    prev_sibling(tree, i).is_some() && max_depth_in(tree, i, subtree_end(tree, i)) < MAX_MENU_DEPTH
}
fn can_outdent(tree: &[MenuRow], i: usize) -> bool {
    tree[i].depth > 0
}

/// Move `i`'s subtree up past its previous sibling's subtree (both keep their internal depths).
fn move_up(tree: &mut Vec<MenuRow>, i: usize) {
    let Some(p) = prev_sibling(tree, i) else {
        return;
    };
    let k = subtree_end(tree, i);
    let block: Vec<MenuRow> = tree.drain(i..k).collect();
    for (off, r) in block.into_iter().enumerate() {
        tree.insert(p + off, r);
    }
}

/// Move `i`'s subtree down past its next sibling's subtree.
fn move_down(tree: &mut Vec<MenuRow>, i: usize) {
    let Some(n) = next_sibling(tree, i) else {
        return;
    };
    let k = subtree_end(tree, i); // [i, k) == [i, n)
    let m = subtree_end(tree, n); // [n, m)
    let next: Vec<MenuRow> = tree[n..m].to_vec();
    let mine: Vec<MenuRow> = tree[i..k].to_vec();
    tree.splice(i..m, next.into_iter().chain(mine));
}

/// Nest `i`'s subtree one level deeper (it becomes the previous sibling's last child).
// `&mut Vec` (not `&mut [_]`) so the signature matches the length-changing ops (move_up/
// move_down) passed alongside it to `apply_op`'s uniform `fn(&mut Vec<MenuRow>, usize)`.
#[allow(clippy::ptr_arg)]
fn indent(tree: &mut Vec<MenuRow>, i: usize) {
    if !can_indent(tree, i) {
        return;
    }
    let k = subtree_end(tree, i);
    for r in &mut tree[i..k] {
        r.depth += 1;
    }
}

/// Un-nest `i`'s subtree one level (WP-faithful: any following same-depth siblings become
/// its children, which falls out of the flat invariant).
#[allow(clippy::ptr_arg)] // uniform `fn(&mut Vec<MenuRow>, usize)` signature — see `indent`.
fn outdent(tree: &mut Vec<MenuRow>, i: usize) {
    if tree[i].depth == 0 {
        return;
    }
    let k = subtree_end(tree, i);
    for r in &mut tree[i..k] {
        r.depth -= 1;
    }
}

/// Where a dragged subtree is dropped. `Before` = as the anchor row's PREVIOUS SIBLING (at the
/// anchor's own depth); `Into` = as the target's LAST child (its depth + 1); `End` = appended at
/// the top level. The `String` is the anchor/target row's cid.
enum DropDest {
    Before(String),
    Into(String),
    End,
}

/// Move the subtree rooted at `src` to `dest`, re-basing every moved row's depth uniformly so the
/// only row that changes parent is the moved root (a `Before` drop places it at the anchor's own
/// depth, a `Into` under the target, an `End` at the top). Returns whether the tree changed.
/// REJECTS (no-op) a drop whose anchor/target lies inside the
/// moving subtree (the is-descendant guard — can't nest a node into its own subtree) and one that
/// would push any moved row past [`MAX_MENU_DEPTH`] (bounce, never silently clamp — matching the
/// keyboard indent's disable and the server's reject). Because it only reorders + re-depths
/// EXISTING rows (unchanged cid/kind/resolved), the keyed `for` relocates their DOM without a
/// rebuild (depth is excluded from `MenuRow`'s `PartialEq`, re-rendered by the reactive class).
/// Fuzz-proven (invariant + cid-multiset preserved) in `design/move-subtree.fuzz.mjs`.
fn move_subtree(tree: &mut Vec<MenuRow>, src: &str, dest: &DropDest) -> bool {
    let Some(i) = index_of(tree, src) else {
        return false;
    };
    let k = subtree_end(tree, i);
    // is-descendant / self guard on the ORIGINAL tree: the anchor/target must survive the cut.
    if let DropDest::Before(cid) | DropDest::Into(cid) = dest {
        let Some(a) = index_of(tree, cid) else {
            return false;
        };
        if a >= i && a < k {
            return false;
        }
    }
    let block: Vec<MenuRow> = tree[i..k].to_vec();
    let mut post: Vec<MenuRow> = Vec::with_capacity(tree.len() - block.len());
    post.extend_from_slice(&tree[..i]);
    post.extend_from_slice(&tree[k..]);

    // Insertion index + the moved root's new depth, computed in the POST-cut Vec so a gap's depth
    // never reads a row that was inside the cut block (must-fix).
    let (ins_at, new_root) = match dest {
        DropDest::End => (post.len(), 0u32),
        DropDest::Before(cid) => {
            let a = index_of(&post, cid).expect("anchor survived the cut");
            // Insert as the anchor's PREVIOUS SIBLING → the anchor's OWN depth. (Using the row
            // ABOVE the gap would land a first-child anchor's block at that shallower depth and
            // silently REPARENT the anchor's whole subtree under the dropped item — a valid,
            // cid-preserving tree the fuzz can't flag, so it's asserted in the fuzz's
            // parent-preservation check instead.)
            (a, post[a].depth)
        }
        DropDest::Into(cid) => {
            let t = index_of(&post, cid).expect("target survived the cut");
            (subtree_end(&post, t), post[t].depth + 1)
        }
    };
    // Re-base by delta (may be negative); reject if the deepest moved row would exceed the cap.
    let block_root = block[0].depth as i64;
    let block_max = block.iter().map(|r| r.depth).max().unwrap_or(0) as i64;
    let delta = new_root as i64 - block_root;
    if block_max + delta > MAX_MENU_DEPTH as i64 {
        return false;
    }
    let mut rebased = block;
    for r in &mut rebased {
        r.depth = (r.depth as i64 + delta) as u32;
    }
    post.splice(ins_at..ins_at, rebased);
    // A genuine no-op (same order + depths) must not dirty the menu.
    if post.len() == tree.len()
        && post
            .iter()
            .zip(tree.iter())
            .all(|(a, b)| a.cid == b.cid && a.depth == b.depth)
    {
        return false;
    }
    *tree = post;
    true
}

/// Apply a gated reorder op to the row with `cid`, marking the tree dirty iff it changed.
/// Gating lives HERE (in the handler), never on a `disabled:` attr (not reactive). A no-op
/// while a save is in flight (B2) so a reorder can't race the post-save re-seed.
fn apply_op(
    saving: Signal<bool>,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    cid: &str,
    can: fn(&[MenuRow], usize) -> bool,
    op: fn(&mut Vec<MenuRow>, usize),
) {
    if saving.get() {
        return;
    }
    let mut changed = false;
    tree.update(|t| {
        if let Some(i) = index_of(t, cid)
            && can(t, i)
        {
            op(t, i);
            changed = true;
        }
    });
    if changed {
        dirty.set(true);
    }
}

/// Apply a completed drag-drop: move the dragged subtree (from the [`DragContext`]) to `dest`,
/// clearing the hover hint and marking the tree dirty iff it changed. A no-op while a save is in
/// flight (B2, mirroring `apply_op`), and `drag.take()` always empties the payload so a bounced or
/// mid-save drop can't leave a stale drag armed.
fn apply_drop(
    saving: Signal<bool>,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    drag: DragContext<String>,
    drop_hint: Signal<String>,
    dest: DropDest,
) {
    drop_hint.set(String::new());
    let Some(src) = drag.take() else {
        return;
    };
    if saving.get() {
        return;
    }
    let mut changed = false;
    tree.update(|t| {
        changed = move_subtree(t, &src, &dest);
    });
    if changed {
        dirty.set(true);
    }
}

/// Remove the row with `cid` AND its whole subtree (no orphans). Confirms when the subtree
/// is non-empty, and drops the removed rows' edit signals. A no-op while saving (B2).
fn remove_row(
    saving: Signal<bool>,
    tree: Signal<Vec<MenuRow>>,
    edits: Signal<HashMap<String, RowEdit>>,
    dirty: Signal<bool>,
    cid: &str,
) {
    if saving.get() {
        return;
    }
    let t = tree.get();
    let Some(i) = index_of(&t, cid) else {
        return;
    };
    let k = subtree_end(&t, i);
    let n = k - i - 1;
    if n > 0 {
        let label = edits
            .get()
            .get(cid)
            .map(|e| e.label.get())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "this item".to_owned());
        if !confirm(&format!(
            "Remove \u{201c}{}\u{201d} and its {} sub-item{}?",
            label,
            n,
            if n == 1 { "" } else { "s" }
        )) {
            return;
        }
    }
    let removed: Vec<String> = t[i..k].iter().map(|r| r.cid.clone()).collect();
    tree.update(|v| {
        v.drain(i..k);
    });
    edits.update(|m| {
        for c in &removed {
            m.remove(c);
        }
    });
    dirty.set(true);
}

/// Whether the row with `cid` may currently perform `can` (reads the live tree).
fn reorder_ok(tree: Signal<Vec<MenuRow>>, cid: &str, can: fn(&[MenuRow], usize) -> bool) -> bool {
    let t = tree.get();
    index_of(&t, cid).map(|i| can(&t, i)).unwrap_or(false)
}

// ── small helpers ─────────────────────────────────────────────────────────────

/// The reorder-button class for its enabled state (greyed via `is-off`, never `disabled`).
fn rbtn_class(ok: bool) -> &'static str {
    if ok { "rbtn" } else { "rbtn is-off" }
}

/// The picker tab's class (highlighted when current).
fn tab_class(current: PickerTab, tab: PickerTab) -> &'static str {
    if current == tab { "tab is-on" } else { "tab" }
}

/// The kind word shown in a row's target tag.
fn kind_word(k: &RowKind) -> &'static str {
    match k {
        RowKind::Post(_) => "Post",
        RowKind::Page(_) => "Page",
        RowKind::Term(_) => "Term",
        RowKind::Custom => "Custom",
    }
}

/// SF14(e): a `Term` row's kind stamp shows its OWNING TAXONOMY's real label
/// ("Categories", "Tags") — never the literal word "Term" — sourced from the
/// SAME server-computed `resolved.taxonomy_label` sidecar `MenuRowView`
/// already carries (the S4 fix-forward to `ResolvedTarget`), never re-derived
/// client-side. Falls back to `kind_word`'s generic word only when that
/// sidecar genuinely has none (Post/Page/Custom, which never carry a
/// taxonomy label at all — or a not-yet-loaded Term row, never actually
/// reachable since `resolved` is seeded from the SAME load that supplies
/// `kind`).
fn kind_display_word(k: &RowKind, resolved: &Option<api::ResolvedTarget>) -> String {
    if matches!(k, RowKind::Term(_))
        && let Some(label) = resolved.as_ref().and_then(|r| r.taxonomy_label.clone())
    {
        return label;
    }
    kind_word(k).to_owned()
}

/// The tag CSS class for a target kind.
fn kind_tag_class(k: &RowKind) -> &'static str {
    match k {
        RowKind::Post(_) => "tag tag--post",
        RowKind::Page(_) => "tag tag--page",
        RowKind::Term(_) => "tag tag--term",
        RowKind::Custom => "tag tag--custom",
    }
}

/// The [`RowKind`] a target implies.
fn kind_of(t: &LinkTarget) -> RowKind {
    match t {
        LinkTarget::Post { id } => RowKind::Post(*id),
        LinkTarget::Page { id } => RowKind::Page(*id),
        LinkTarget::Term { id } => RowKind::Term(*id),
        LinkTarget::Custom { .. } => RowKind::Custom,
    }
}

/// Validate a Custom-link URL for the editor, returning the sanitized value or a message.
/// Distinguishes whitespace from a bad scheme (mirroring the link toolbar) and defers the
/// scheme verdict to [`ferropress_core::sanitize_href`] — the SAME allow-list the server
/// enforces (pure, wasm-safe, can't drift).
fn validate_custom_url(raw: &str) -> Result<String, String> {
    let u = raw.trim();
    if u.is_empty() {
        return Err("Enter a URL for the custom link.".to_owned());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("A URL can\u{2019}t contain spaces.".to_owned());
    }
    match ferropress_core::sanitize_href(u) {
        Some(clean) => Ok(clean),
        None => Err("Use an http(s), mailto, tel, or site-relative (/\u{2026}) link.".to_owned()),
    }
}

/// A native `window.confirm`. Defaults to `true` when unavailable (a browser always has it).
fn confirm(message: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.confirm_with_message(message).ok())
        .unwrap_or(true)
}

/// Focus the "+ Add item" button (the picker opener), restoring focus after the modal closes.
fn focus_add_item_button() {
    use wasm_bindgen::JsCast;
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && let Ok(Some(el)) = doc.query_selector(".menubar button")
        && let Ok(html) = el.dyn_into::<web_sys::HtmlElement>()
    {
        let _ = html.focus();
    }
}

/// Focus the first input in the (just-opened) picker modal, on the next tick.
fn focus_first_modal_input() {
    use wasm_bindgen::JsCast;
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Ok(Some(el)) = doc.query_selector(".media-modal input")
            && let Ok(html) = el.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = html.focus();
        }
    });
}

/// Focus a prefilled text field by id and select its text, on the next tick (as
/// [`focus_field`]), so typing replaces the suggestion rather than appending to it —
/// the way the browser's own `prompt()` dialog presented a default value.
fn select_field(id: &str) {
    use wasm_bindgen::JsCast;
    let id = id.to_owned();
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Some(el) = doc.get_element_by_id(&id)
            && let Ok(input) = el.dyn_into::<web_sys::HtmlInputElement>()
        {
            let _ = input.focus();
            input.select();
        }
    });
}

/// Focus one element by id, on the next tick (so a just-mounted/reactively-swapped
/// element exists in the DOM first) — the Terms/TermEditor SF16 focus-management
/// idiom: a returned list's heading (`tabindex="-1"`, a landmark rather than a
/// control) or a form field a server error names (`#term-editor-slug`).
fn focus_field(id: &str) {
    use wasm_bindgen::JsCast;
    let id = id.to_owned();
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        if let Some(doc) = web_sys::window().and_then(|w| w.document())
            && let Some(el) = doc.get_element_by_id(&id)
            && let Ok(html) = el.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = html.focus();
        }
    });
}

/// Install a `beforeunload` guard so a tab close/reload while a menu edit is unsaved
/// prompts the browser's leave-confirmation. Gated on being IN the menu editor (F8): a
/// menu action that 401s routes to Login but leaves `dirty` set, and without the view
/// gate the guard would then fire a spurious prompt on the unrelated Posts list.
/// `guards`: one `(dirty, expected_view)` pair per unsaved-changes editor — SF16
/// widens this from the menu editor alone to also cover `View::TermEditor`, sharing
/// the ONE app-wide `view` signal (there is only ever one `Signal<View>`) rather
/// than installing a second, independent `beforeunload` listener.
fn install_beforeunload_guard(view: Signal<View>, guards: Vec<(Signal<bool>, View)>) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let Some(window) = web_sys::window() else {
        return;
    };
    let cb = Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(
        move |e: web_sys::BeforeUnloadEvent| {
            let current = view.get();
            if guards
                .iter()
                .any(|(dirty, expected)| dirty.get() && current == *expected)
            {
                e.prevent_default();
                e.set_return_value("");
            }
        },
    );
    let _ = window.add_event_listener_with_callback("beforeunload", cb.as_ref().unchecked_ref());
    cb.forget();
}
