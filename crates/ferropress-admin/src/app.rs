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
use rinch_web::{Editor, EditorHandle, TabBehavior, create_editor};
use wasm_bindgen_futures::spawn_local;

use ferropress_editor_bridge as bridge;
use ferropress_form_view::{FormValues, MediaChosen, OnFormChange, OnPickMedia, SchemaForm};
use ferropress_render_form::{FormSchema, SettingRefs};

use crate::api::{self, PostSummary, UserDto};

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
mod menus;
mod meta_fields;
mod nav;
mod nav_bar;
mod page_editor;
mod post_editor;
mod profile;
mod publish_date;
mod redirects;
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
use menus::{MenuCtx, menu_editor_may_leave, menu_editor_view, menus_view, open_menus};
use meta_fields::{featured_field, page_meta_fields, slug_field, status_field};
use nav_bar::{NavCtx, admin_nav};
use page_editor::{PageMeta, new_page, open_page, preview_page, save_page};
use post_editor::{new_post, open_post, preview_post, save_post};
use profile::{ProfileScreen, profile_view};
use publish_date::{PublishDate, publish_date_field, save_label_now};
use redirects::{RedirectsScreen, redirects_view};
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
    /// Every redirect, and one redirect's form (`redirects`, Administrator-only).
    Redirects,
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
    let redirects_screen = RedirectsScreen::new(view, auth);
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
        redirects: redirects_screen,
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
                View::Redirects => div { {redirects_view(__scope, redirects_screen)} },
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

                View::Menus => div { {menus_view(__scope, menu)} },
                View::MenuEditor => div { {menu_editor_view(__scope, menu, terms)} },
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

/// A native `window.confirm`. Defaults to `true` when unavailable (a browser always has it).
fn confirm(message: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.confirm_with_message(message).ok())
        .unwrap_or(true)
}

/// Focus the first input in a just-opened `.media-modal` (the media and menu-item pickers),
/// on the next tick.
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

#[cfg(test)]
mod tests {
    use super::{api, resolve_delete_term_identity};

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
}
