//! The admin SPA: one whole-page rinch app driven by a `Signal<View>` (login → home →
//! content list → editor, plus Settings/Plugins and the other screens) and a `Signal<EntityKind>`
//! axis that shares the list + editor between flat Posts and hierarchical Pages (nested
//! `/parent/child` permalinks + a parent/menu_order/template). Ported from the
//! letterpress "composing room" mockup (`design/mockup.html`).
//!
//! The rich-text editor is rinch's `Editor` (re-exported by `rinch-web`); content
//! crosses the wire as Ferropress `BlockTree` JSON and is converted to/from the
//! editor's `DocNode` by `ferropress-editor-bridge`. The `EditorHandle` lives in a
//! `Signal` (which is `Copy`) so every nested reactive closure can obtain a clone
//! with `.get()` — no ownership threading.
//!
//! This module is the root: [`app`] builds every screen's state once and
//! dispatches on [`View`]. Each screen lives in its own module, as a `Copy`
//! state bundle (`MediaScreen`, `SettingsScreen`, …) with an `open` method and
//! a `*_view` component. A new screen adds a [`View`] variant, its module, its
//! bundle built in [`app`] and a dispatch arm here, a field on `NavCtx` and a
//! `go` arm (`nav_bar`), and a nav entry (`nav`). The items every screen shares
//! ([`AuthCtx`], [`Load`], the DOM helpers) are imported here, so a screen
//! module reaches them as `super::…`.

use std::collections::{HashMap, HashSet};

use rinch::prelude::*;
use rinch_web::create_editor;
use wasm_bindgen_futures::spawn_local;

use ferropress_editor_bridge as bridge;
use ferropress_form_view::{MediaChosen, OnPickMedia};

use crate::api::{self, PostSummary, UserDto};

mod api_tokens;
mod cell_editor;
mod comments;
mod content_list;
mod content_rows;
mod content_table;
mod content_trash;
mod dom;
mod drawer;
mod editor_fields;
mod editor_screen;
mod editor_send;
mod figure_card;
mod figure_clipboard;
mod figure_store;
mod form_choices;
mod forms;
mod home;
mod home_model;
mod home_view;
mod icons;
mod image_insert;
mod import;
mod inbox;
mod link_popover;
mod login;
mod media_browse;
mod media_library;
mod media_old_paths;
mod media_picker;
mod media_upload;
mod menus;
mod meta_fields;
mod modal;
mod nav;
mod nav_bar;
mod page_editor;
mod plugins;
mod post_editor;
mod profile;
mod publish_date;
mod redirects;
mod reports;
mod scheme;
mod select_options;
mod session;
mod settings;
mod taxonomy;
mod term_editor;
mod term_form;
mod terms_list;
mod terms_table;
mod terms_view;
mod themes;
mod toolbar;
mod users;
mod users_model;
mod users_view;
mod widgets;

// Shared by the screen modules (as `super::…`).
use content_list::{EntityKind, open_pages_list, open_posts_list};
use dom::{confirm, copy_text, focus_field, focus_first_modal_input, select_field};
use editor_screen::{EditorCtx, editor_may_leave, set_featured_via_picker};
use menus::{MenuCtx, menu_editor_may_leave, open_menus};
use session::{AuthCtx, avatar_initial, can_upload_media, display_name, is_admin, is_editor_plus};
use settings::SettingsTarget;
use taxonomy::{
    StagedOrAssigned, StagedTag, TermsCtx, VocabLoad, commit_buffers_for_save,
    fetch_hierarchical_trees, invalidate_vocab, load_vocab, mark_rejected_staged_tag,
    missing_term_id, multiple_cap_message, refresh_vocab, reseed_terms, seed_terms, singularize,
};
use term_editor::{
    edit_term, start_new_term, term_editor_may_leave, term_editor_taxonomy_hierarchical,
    term_form_panel,
};
use terms_view::TermsViewCtx;

// The root's own: each screen's state and view.
use comments::{CommentsScreen, comments_view};
use content_rows::StatusTab;
use content_table::content_list_view;
use dom::install_beforeunload_guard;
use editor_fields::Invalid;
use editor_screen::editor_view;
use forms::{FormsScreen, form_editor_view, forms_view};
use home::{HomeScreen, ListCtx};
use home_view::home_view;
use icons::{Icon, icon};
use import::{ImportScreen, import_view};
use inbox::{InboxScreen, inbox_view};
use login::login_plate;
use media_library::{MediaScreen, media_view};
use media_picker::{Chosen, Picker, media_picker};
use menus::{menu_editor_view, menus_view};
use nav_bar::{NavCtx, admin_nav, install_hash_routing};
use page_editor::PageMeta;
use plugins::{PluginsScreen, plugins_view};
use profile::{ProfileScreen, profile_view};
use publish_date::PublishDate;
use redirects::{RedirectsScreen, redirects_view};
use reports::{Reports, reports_view};
use settings::{SettingsScreen, settings_view};
use terms_list::terms_list;
use themes::{ThemesScreen, themes_view};
use users::UsersScreen;
use users_view::users_view;
use widgets::{WidgetsScreen, widgets_view};

/// Which of the three views is showing. `Boot` is the transient initial state while
/// the session cookie is checked.
#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    Boot,
    Login,
    /// The landing screen after sign-in: drafts to finish, what's scheduled,
    /// comments waiting, a quick draft and the site's state.
    Home,
    List,
    Editor,
    Settings,
    Plugins,
    /// The nav-menu "cabinet": the menus list + the theme-location assignment panel.
    Menus,
    /// Editing ONE menu's item tree (the reorderable forest + the add-item picker).
    MenuEditor,
    /// One taxonomy's terms: the form that adds or edits a term (Name/Slug/
    /// Description/Parent/Delete) beside the flat-with-depth term table.
    Terms,
    /// The media library: browse, upload, alt text, delete (`media_library`).
    Media,
    /// The theme's widget areas: add, remove, reorder, edit (`widgets`, Editor+).
    Widgets,
    /// Comment moderation: the pending/approved/spam/trash queues (`comments`, Editor+).
    Comments,
    /// The accounts list and one account's editor (`users`, Administrator-only).
    Users,
    /// Every form and the trash (`forms`, Editor+).
    Forms,
    /// One form's editor: its body on the sheet, its settings beside it.
    FormEditor,
    /// What visitors sent through the forms (`inbox`, Editor+).
    Submissions,
    /// Every redirect, and one redirect's form (`redirects`, Administrator-only).
    Redirects,
    /// Bring a WordPress site in from its export (`import`, Administrator-only).
    Import,
    /// Your own display name and password (`profile`, every role).
    Profile,
    /// The theme editor (`themes`, Administrator-only, under Appearance): the
    /// theme list and each theme's screens, routed by the URL fragment.
    Themes,
}

/// Load state of a fetched list.
#[derive(Clone, Copy, PartialEq)]
enum Load {
    Loading,
    Ready,
    Error,
}

/// The signed-in shell's content region: where "Skip to content" lands.
const MAIN_ID: &str = "fp-main";

#[component]
pub fn app() -> NodeHandle {
    // The light/dark choice goes on first, so nothing paints in the wrong scheme.
    let scheme = scheme::SchemeCtx::install();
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
    // The active theme's page templates, for the editor's Template picker. Fetched
    // each time the pages list opens (the active theme can change in between).
    let templates = Signal::new(Vec::<api::TemplateOption>::new());

    // Editor view. The handle lives in a Signal (Copy) so it flows into every
    // closure freely; `.get()` returns a clone of the underlying `Rc` editor.
    // Markdown shortcuts are the bridge's, not rinch's: only those whose result a
    // save keeps (no `[ ]` task list or `==` highlight). Installed
    // before anything is loaded, as `add_plugin` resets the undo history.
    let editor = Signal::new({
        let handle = create_editor();
        handle.add_plugin(std::rc::Rc::new(bridge::MarkdownShortcuts));
        // The figure store keeps what this editor's document and history reach.
        figure_store::attach(handle.clone());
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
    let inbox_screen = InboxScreen::new(view, auth);
    let forms_screen = FormsScreen::new(editor, editor_session, picker, inbox_screen, view, auth);
    let import_screen = ImportScreen::new(view, auth);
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
        panel: Signal::new(editor_screen::panel_open_default()),
        excerpt: Signal::new(String::new()),
        save_state: editor_screen::SaveState::new(page_meta),
        trash: content_trash::TrashCall {
            trash: content_trash::Trash::new(),
            notice,
            auth,
            posts,
            pages: page_list,
            state: list_state,
        },
        forms: form_choices::FormChoices::new(auth),
    };
    // A figure copied here keeps its block when pasted into another tab's editor.
    figure_clipboard::install(editor_ctx);
    // Taxonomy MANAGEMENT (View::Terms) — a separate bundle from
    // `terms` (the post editor's own vocabulary + assignment state); see
    // `TermsViewCtx`'s own doc comment.
    let terms_view = TermsViewCtx::new(terms, view, notice, toast, auth);

    // Nav-menu editor (Editor+). One Copy bundle threads the many signals through the
    // two menu views + their helpers (the AuthCtx discipline).
    // The outcome of a write whose screen is no longer shown (issue #95).
    let reports = Reports::new(me_user);

    let menu = MenuCtx::new(view, notice, toast, reports, auth);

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

    let settings = SettingsScreen::new(notice, toast, view, reports, auth, on_pick_media);
    let plugins = PluginsScreen::new(settings, notice, view, auth);
    let widgets_screen = WidgetsScreen::new(notice, view, reports, auth, on_pick_media);
    let comments_screen = CommentsScreen::new(notice, view, auth);
    let themes = ThemesScreen::new(view, me_user, auth, settings, scheme);
    // The Posts/Pages status tab, shared so Home's "All drafts" opens the list on
    // its Drafts tab.
    let list_tab = Signal::new((EntityKind::Post, StatusTab::All));
    let home = HomeScreen::new(
        editor_ctx,
        ListCtx {
            posts,
            state: list_state,
            tab: list_tab,
            terms,
        },
        comments_screen,
        me_user,
        view,
        auth,
    );

    // Guard a browser tab-close/reload while an edit is unsaved in the menu, term or
    // widget editor (the in-app exit paths are guarded by a confirm; this catches the
    // ones the app can't intercept).
    let themes_unsaved = themes.unsaved();
    install_beforeunload_guard(
        menu.view,
        vec![
            (Box::new(move || menu.dirty.get()), View::MenuEditor),
            (Box::new(move || terms_view.dirty.get()), View::Terms),
            (Box::new(move || widgets_screen.dirty.get()), View::Widgets),
            (
                Box::new(move || profile_screen.secret_at_stake.get()),
                View::Profile,
            ),
            (Box::new(move || themes_unsaved.get()), View::Themes),
            (
                Box::new(move || editor_screen::save_state::is_dirty(editor_ctx)),
                View::Editor,
            ),
        ],
    );

    // Boot: pick login vs list from the session cookie (`GET /admin/api/me`).
    spawn_local(async move {
        match api::me().await {
            api::Auth::User(session) => {
                me_user.set(Some(session.user));
                auth.site_timezone.set(session.timezone);
                // Boot and sign-in land on Home.
                home.sign_in();
                // The nav names one entry per taxonomy, so fetch the vocabulary
                // now rather than on the first post opened.
                load_vocab(terms, auth);
                // An address in the theme editor (a reload, a pasted link) opens
                // that screen instead.
                themes.land();
            }
            // 401 or any error → show the login view (login surfaces real errors).
            _ => view.set(View::Login),
        }
    });

    let nav = NavCtx {
        view,
        kind,
        editor: editor_ctx,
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
        home,
        users: users_screen,
        redirects: redirects_screen,
        forms: forms_screen,
        inbox: inbox_screen,
        import: import_screen,
        profile: profile_screen,
        plugins,
        settings,
        themes,
        scheme,
        drawer: drawer::Drawer::install(),
    };
    install_hash_routing(nav);
    // A Memo, so the nav is built once per sign-in, not once per view change.
    let signed_in = Memo::new(move || !matches!(view.get(), View::Boot | View::Login));

    // The sidebar folds to icons while writing, so the document gets the room.
    let drawer = nav.drawer;

    rsx! {
        div { class: "fp-admin",
            if signed_in.get() {
                div {
                    // The editor folds the sidebar to an icon rail.
                    class: move || if matches!(view.get(), View::Editor | View::FormEditor) { "shell shell--rail" } else { "shell" },
                    // The first stop for the keyboard: past the sidebar, into
                    // the screen. Hidden until focused. A button, not an
                    // `<a href="#…">`: the address's fragment is the theme
                    // editor's route, and a fragment jump would leave it.
                    button {
                        class: "skip-link",
                        r#type: "button",
                        onclick: move || dom::focus_field(MAIN_ID),
                        "Skip to content"
                    }
                    {admin_nav(__scope, nav)}
                    // A tap beside the open drawer closes it.
                    div {
                        class: move || if drawer.is_open() { "scrim is-shown" } else { "scrim" },
                        onclick: move || drawer.close(),
                    }
                    // Focusable from script only (the skip link's target).
                    main { class: "main", id: MAIN_ID, tabindex: "-1",
                        // Narrow windows: the strip that opens the sidebar drawer.
                        div { class: "shell__top",
                            button {
                                class: "iconbtn",
                                r#type: "button",
                                id: drawer::MENU_ID,
                                aria-label: "Menu",
                                aria-controls: drawer::SIDE_ID,
                                aria-expanded: move || if drawer.is_open() { "true" } else { "false" },
                                onclick: move || drawer.toggle(),
                                {icon(__scope, Icon::Menu)}
                            }
                            span { class: "brand__mark", aria-hidden: "true", "\u{2295}" }
                            span { class: "brand__word", "Ferropress" }
                        }
                        match view.get() {
                            // Each arm keeps the DOM it always had: these views return their own
                            // root `div`; the screens below are wrapped in one here.
                            View::Home => div { {home_view(__scope, home)} },
                            View::List => {content_list_view(__scope, editor_ctx, page_meta, posts, page_list, list_state, list_tab)},
                            View::Editor => {editor_view(__scope, editor_ctx, page_meta, posts, page_list, list_state, templates)},
                            View::Settings => {settings_view(__scope, settings)},
                            View::Plugins => {plugins_view(__scope, plugins)},
                            View::Media => div { {media_view(__scope, media_screen)} },
                            View::Widgets => div { {widgets_view(__scope, widgets_screen)} },
                            View::Comments => div { {comments_view(__scope, comments_screen)} },
                            View::Users => div { {users_view(__scope, users_screen)} },
                            View::Redirects => div { {redirects_view(__scope, redirects_screen)} },
                            View::Forms => div { {forms_view(__scope, forms_screen)} },
                            View::FormEditor => {form_editor_view(__scope, forms_screen)},
                            View::Submissions => div { {inbox_view(__scope, inbox_screen)} },
                            View::Import => div { {import_view(__scope, import_screen)} },
                            View::Profile => div { {profile_view(__scope, profile_screen)} },
                            View::Themes => div { {themes_view(__scope, themes)} },
                            View::Menus => div { {menus_view(__scope, menu)} },
                            View::MenuEditor => div { {menu_editor_view(__scope, menu, terms)} },
                            View::Terms => div { {terms_list(__scope, terms_view)} },
                            // Never shown here: `signed_in` is false on these.
                            View::Boot | View::Login => "",
                        }
                    }
                }
            } else {
                match view.get() {
                    // ── LOGIN ──────────────────────────────────────────────────────
                    View::Login => div { class: "login",
                        div { class: "ruler" }
                        div { class: "login__stage",
                            div { class: "login__plate",
                                div { class: "brand",
                                    span { class: "regmark", style: "font-size:1.7rem", "\u{2295}" }
                                    h1 { class: "brand__word", "Ferropress" }
                                }
                                p { class: "brand__sub", "Composing room" }
                                {login_plate(__scope, auth, home, terms, themes)}
                            }
                        }
                        p { class: "login__footer", "Build proofs \u{00B7} press live" }
                    },
                    _ => div { class: "login",
                        div { class: "ruler" }
                        div { class: "login__stage",
                            p { class: "login__boot", role: "status", "Opening the composing room\u{2026}" }
                        }
                    },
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

            // What a write answered once its screen was gone (a Save, then a switch).
            {reports_view(__scope, reports)}
        }
    }
}
