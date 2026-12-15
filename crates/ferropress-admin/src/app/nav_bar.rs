//! The admin sidebar, shown beside every signed-in view
//! (`design/revamp/layout.html`): the brand, a link to the public site, the
//! screens in their groups (from [`nav::nav_sections`]), and at its foot you
//! (your profile), the light/dark switch and "Sign out". The entry for the
//! screen showing is marked `aria-current="page"`, nested views included (see
//! [`nav::active_target`]); an entry's sub-list opens while it or one of its
//! sub-entries is showing. Below 900px wide the sidebar is a drawer.
//!
//! Leaving a view through the nav runs the same guard as that view's own back
//! button: an unsaved menu or term asks first, and the post editor commits any
//! half-typed tag before it is torn down.

use rinch::prelude::*;
use rinch::reactive::{Effect, untracked};
use wasm_bindgen_futures::spawn_local;

use super::comments::CommentsScreen;
use super::drawer::{Drawer, SIDE_ID};
use super::forms::FormsScreen;
use super::home::HomeScreen;
use super::icons::{Icon, icon};
use super::import::ImportScreen;
use super::inbox::InboxScreen;
use super::media_library::MediaScreen;
use super::nav::{self, NavEntry, NavTarget, Route};
use super::plugins::PluginsScreen;
use super::profile::ProfileScreen;
use super::redirects::RedirectsScreen;
use super::scheme::SchemeCtx;
use super::settings::SettingsScreen;
use super::terms_list::open_terms_view;
use super::themes::{ThemeRoute, ThemesScreen, forget_address};
use super::users::UsersScreen;
use super::widgets::WidgetsScreen;
use super::{
    AuthCtx, EditorCtx, EntityKind, Load, MenuCtx, TermsCtx, TermsViewCtx, View, api,
    avatar_initial, display_name, editor_may_leave, is_editor_plus, menu_editor_may_leave,
    open_menus, open_pages_list, open_posts_list, term_editor_may_leave,
};
use crate::api::{PostSummary, UserDto};

/// Every signal the nav reads or a nav click drives. All `Copy`, like the
/// other context bundles.
#[derive(Clone, Copy)]
pub(super) struct NavCtx {
    pub(super) view: Signal<View>,
    pub(super) kind: Signal<EntityKind>,
    /// The post/page editor, asked before it is left.
    pub(super) editor: EditorCtx,
    /// The post/page editor's document generation (`EditorCtx::editor_session`).
    pub(super) editor_session: Signal<u64>,
    pub(super) me_user: Signal<Option<UserDto>>,
    pub(super) notice: Signal<String>,
    pub(super) auth: AuthCtx,
    pub(super) posts: Signal<Vec<PostSummary>>,
    pub(super) page_list: Signal<Vec<api::PageSummary>>,
    pub(super) list_state: Signal<Load>,
    pub(super) templates: Signal<Vec<api::TemplateOption>>,
    pub(super) terms: TermsCtx,
    pub(super) terms_view: TermsViewCtx,
    pub(super) menu: MenuCtx,
    pub(super) media: MediaScreen,
    pub(super) widgets: WidgetsScreen,
    pub(super) comments: CommentsScreen,
    pub(super) forms: FormsScreen,
    pub(super) inbox: InboxScreen,
    pub(super) home: HomeScreen,
    pub(super) users: UsersScreen,
    pub(super) redirects: RedirectsScreen,
    pub(super) import: ImportScreen,
    pub(super) profile: ProfileScreen,
    pub(super) plugins: PluginsScreen,
    pub(super) settings: SettingsScreen,
    pub(super) themes: ThemesScreen,
    pub(super) scheme: SchemeCtx,
    /// Whether the sidebar is open as a drawer (narrow windows only).
    pub(super) drawer: Drawer,
}

/// Run the showing view's leave guard. `false` means the user chose to stay.
fn leave_current_view(ctx: NavCtx) -> bool {
    match ctx.view.get() {
        View::Editor => editor_may_leave(ctx.editor),
        View::MenuEditor => menu_editor_may_leave(ctx.menu),
        View::Terms => term_editor_may_leave(ctx.terms_view),
        View::Widgets => ctx.widgets.may_leave(),
        View::Users => ctx.users.may_leave(),
        View::Redirects => ctx.redirects.may_leave(),
        View::FormEditor => ctx.forms.may_leave(),
        View::Profile => ctx.profile.may_leave(),
        View::Themes => ctx.themes.may_leave(),
        _ => true,
    }
}

/// Leave the showing view for your profile (your name at the foot).
fn open_profile(ctx: NavCtx) {
    ctx.drawer.close();
    if ctx.view.get() == View::Profile || !leave_current_view(ctx) {
        return;
    }
    forget_address();
    ctx.editor_session.update(|g| *g += 1);
    ctx.profile.open();
}

/// Open `target`, after the showing view agrees to be left.
fn go(ctx: NavCtx, target: NavTarget) {
    ctx.drawer.close();
    if !leave_current_view(ctx) {
        return;
    }
    // The theme editor's address belongs to its screens only.
    forget_address();
    // Moving on voids whatever post/page document was opening or saving: a
    // post clicked on the list that loads after the user went elsewhere must
    // not pull them into the editor (`open_post`/`open_page` and the saves
    // drop a result whose generation moved).
    ctx.editor_session.update(|g| *g += 1);
    match target {
        NavTarget::Home => ctx.home.open(),
        // The sidebar opens a list unfiltered (the editor's way back keeps the tab).
        NavTarget::Posts => {
            ctx.home.list.show_all();
            open_posts_list(
                ctx.kind,
                ctx.posts,
                ctx.list_state,
                ctx.editor.trash.trash,
                ctx.terms,
                ctx.notice,
                ctx.view,
                ctx.auth,
            )
        }
        NavTarget::Pages => {
            ctx.home.list.show_all();
            open_pages_list(
                ctx.kind,
                ctx.page_list,
                ctx.list_state,
                ctx.editor.trash.trash,
                ctx.templates,
                ctx.notice,
                ctx.view,
                ctx.auth,
            )
        }
        NavTarget::Taxonomy(key) => {
            ctx.terms_view.active_taxonomy.set(key);
            open_terms_view(ctx.terms_view);
        }
        NavTarget::Taxonomies => open_terms_view(ctx.terms_view),
        NavTarget::Media => ctx.media.open(),
        NavTarget::Menus => open_menus(ctx.menu),
        NavTarget::Widgets => ctx.widgets.open(),
        NavTarget::Comments => ctx.comments.open(),
        NavTarget::Forms => ctx.forms.open(),
        NavTarget::Submissions => ctx.inbox.open_for(None),
        NavTarget::Users => ctx.users.open(),
        NavTarget::Redirects => ctx.redirects.open(),
        NavTarget::Import => ctx.import.open(),
        NavTarget::Plugins => ctx.plugins.open(),
        NavTarget::Settings => ctx.settings.open_site(),
        NavTarget::Appearance => ctx.settings.open_appearance(),
        NavTarget::ThemeEditor => ctx.themes.show(ThemeRoute::List),
    }
}

/// Route the URL fragment: one `hashchange` listener for the whole admin.
/// An address in the theme editor (a link between its screens, the back and
/// forward buttons, a pasted link) runs the showing view's leave guard, then
/// opens that screen; leaving the theme editor's addresses by going back
/// returns to Appearance. A refused leave puts the address back.
pub(super) fn install_hash_routing(ctx: NavCtx) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let Some(window) = web_sys::window() else {
        return;
    };
    let cb =
        Closure::<dyn FnMut(web_sys::HashChangeEvent)>::new(move |_: web_sys::HashChangeEvent| {
            let hash = web_sys::window()
                .and_then(|w| w.location().hash().ok())
                .unwrap_or_default();
            let on_themes = ctx.view.get() == View::Themes;
            match ThemeRoute::parse(&hash) {
                // The theme editor writing its own address: nothing to do.
                Some(route) if on_themes && route == ctx.themes.route() => {}
                Some(route) => {
                    if leave_current_view(ctx) {
                        ctx.editor_session.update(|g| *g += 1);
                        ctx.themes.show(route);
                    } else if on_themes {
                        ctx.themes.restore_address();
                    } else {
                        forget_address();
                    }
                }
                None if on_themes => {
                    if leave_current_view(ctx) {
                        ctx.settings.open_appearance();
                    } else {
                        ctx.themes.restore_address();
                    }
                }
                None => {}
            }
        });
    let _ = window.add_event_listener_with_callback("hashchange", cb.as_ref().unchecked_ref());
    cb.forget();
}

/// Sign out, claiming it only if the server really cleared the (HttpOnly)
/// cookie: JS can't clear it, so a failed logout must not fake it.
fn sign_out(ctx: NavCtx) {
    ctx.drawer.close();
    spawn_local(async move {
        match api::logout().await {
            Ok(()) => {
                ctx.me_user.set(None);
                ctx.view.set(View::Login);
                // SF17: the explicit session-end vocabulary clear.
                ctx.auth.clear_vocab();
            }
            Err(_) => ctx
                .notice
                .set("Couldn't sign out \u{2014} check your connection and try again.".to_owned()),
        }
    });
}

/// A top-level entry's icon.
fn entry_icon(target: &NavTarget) -> Icon {
    match target {
        NavTarget::Home => Icon::Home,
        NavTarget::Posts => Icon::Post,
        NavTarget::Pages => Icon::Page,
        NavTarget::Media => Icon::Media,
        NavTarget::Comments => Icon::Comment,
        NavTarget::Forms | NavTarget::Submissions => Icon::Form,
        NavTarget::Taxonomy(_) | NavTarget::Taxonomies => Icon::Tag,
        NavTarget::Appearance => Icon::Brush,
        NavTarget::ThemeEditor => Icon::Code,
        NavTarget::Menus => Icon::Menu,
        NavTarget::Widgets => Icon::Widgets,
        NavTarget::Users => Icon::Users,
        NavTarget::Plugins => Icon::Plug,
        NavTarget::Redirects => Icon::Redirect,
        NavTarget::Import => Icon::Import,
        NavTarget::Settings => Icon::Gear,
    }
}

/// The public site's host, for the link under the brand (the admin is served
/// by the site itself, so it is this page's host).
fn site_host() -> String {
    web_sys::window()
        .and_then(|w| w.location().host().ok())
        .unwrap_or_default()
}

/// One entry: a top-level one carries its icon (and, for Comments, the count
/// waiting); a sub-entry is its label alone.
#[component]
fn nav_link(
    ctx: NavCtx,
    entry: NavEntry,
    active: Memo<Option<NavTarget>>,
    top_level: bool,
) -> NodeHandle {
    let lit_target = entry.target.clone();
    let lit = Memo::new(move || nav::is_active(&lit_target, &active.get()));
    let click_target = entry.target.clone();
    let badged = entry.target == NavTarget::Comments;
    let comments = ctx.comments;
    let label = entry.label.clone();
    let title = entry.label.clone();
    let glyph = top_level.then(|| icon(__scope, entry_icon(&entry.target)));
    rsx! {
        button {
            class: "nav__link",
            r#type: "button",
            title: title,
            aria-current: move || if lit.get() { "page" } else { "false" },
            onclick: move || go(ctx, click_target.clone()),
            {glyph}
            span { class: "label", {label} }
            if badged && comments.counts.get().pending > 0 {
                span {
                    class: "count",
                    aria-label: move || format!("{} waiting", comments.counts.get().pending),
                    {move || comments.counts.get().pending.to_string()}
                }
            }
        }
    }
}

/// The sidebar. Rendered once beside the signed-in views.
#[component]
pub(super) fn admin_nav(ctx: NavCtx) -> NodeHandle {
    let sections = Memo::new(move || {
        nav::nav_sections(&nav::nav_entries(
            &ctx.me_user.get(),
            ctx.terms.vocab_load.get(),
            &ctx.terms.taxonomies.get(),
        ))
    });
    let active = Memo::new(move || {
        nav::active_target(&Route {
            view: ctx.view.get(),
            kind: ctx.kind.get(),
            settings_target: &ctx.settings.target.get(),
            active_taxonomy: &ctx.terms_view.active_taxonomy.get(),
        })
    });

    // The Comments entry's pending count: fetched whenever the signed-in user changes
    // (boot, sign-in, sign-out), and only for a role that may moderate. The Comments
    // screen refreshes it on every fetch after that.
    let comments = ctx.comments;
    Effect::new(move || {
        let may_moderate = is_editor_plus(&ctx.me_user.get());
        // Only the user is a dependency: the fetch's own signal reads must not
        // re-run this.
        untracked(|| {
            if may_moderate {
                comments.refresh_counts();
            } else {
                comments.clear_counts();
            }
        });
    });

    // A form embed's "Edit form" (in a post or page) opens the form editor once the
    // entry may be left, through the same guard as the nav.
    let choices = ctx.editor.forms;
    Effect::new(move || {
        let Some(uuid) = choices.edit.get() else {
            return;
        };
        untracked(|| {
            choices.edit.set(None);
            if leave_current_view(ctx) {
                forget_address();
                ctx.editor_session.update(|g| *g += 1);
                ctx.forms.edit(uuid);
            }
        });
    });

    let host = site_host();
    let dark = ctx.scheme.dark;
    let on_profile = move || ctx.view.get() == View::Profile;
    let side = rsx! {
        aside {
            class: move || if ctx.drawer.is_open() { "side is-open" } else { "side" },
            id: SIDE_ID,
            // Focusable so opening the drawer can move focus here. Escape is
            // armed below, on rinch's dismiss stack.
            tabindex: "-1",
            div { class: "brand",
                span { class: "brand__mark", aria-hidden: "true", "\u{2295}" }
                span { class: "brand__word", "Ferropress" }
            }
            a {
                class: "side__site",
                href: "/",
                target: "_blank",
                rel: "noopener",
                title: "View the site in a new tab",
                span { class: "label", {host.clone()} }
                {icon(__scope, Icon::External)}
            }
            nav { class: "side__nav", aria-label: "Admin",
                for section in sections.get() {
                    // Home stands above the groups, under no heading.
                    let heading = section.group.heading();
                    div { key: heading, class: "group",
                        if !heading.is_empty() {
                            p { class: "group__name", {heading} }
                        }
                        ul { class: "nav",
                            for item in section.items.clone() {
                                let open_item = item.clone();
                                let open = Memo::new(move || open_item.is_open(&active.get()));
                                let children = item.children.clone();
                                li { key: item.key(),
                                    {nav_link(__scope, ctx, item.entry.clone(), active, true)}
                                    if open.get() {
                                        ul { class: "sub",
                                            for child in children.clone() {
                                                li { key: child.key(),
                                                    {nav_link(__scope, ctx, child.clone(), active, false)}
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "side__foot",
                // You: opens your profile (display name, password, API tokens).
                button {
                    class: "side__me",
                    r#type: "button",
                    title: "Your profile",
                    aria-current: move || if on_profile() { "page" } else { "false" },
                    onclick: move || open_profile(ctx),
                    span { class: "avatar", aria-hidden: "true", {move || avatar_initial(&ctx.me_user.get())} }
                    span { class: "who",
                        span { class: "who__name", {move || display_name(&ctx.me_user.get())} }
                        small { {move || ctx.me_user.with(|u| u.as_ref().map(|u| api::role_label(&u.role))).unwrap_or_default()} }
                    }
                }
                button {
                    class: "iconbtn",
                    r#type: "button",
                    aria-label: move || if dark.get() { "Switch to light" } else { "Switch to dark" },
                    title: move || if dark.get() { "Switch to light" } else { "Switch to dark" },
                    onclick: move || ctx.scheme.toggle(),
                    if dark.get() {
                        {icon(__scope, Icon::Sun)}
                    } else {
                        {icon(__scope, Icon::Moon)}
                    }
                }
                button {
                    class: "iconbtn",
                    r#type: "button",
                    aria-label: "Sign out",
                    title: "Sign out",
                    onclick: move || sign_out(ctx),
                    {icon(__scope, Icon::SignOut)}
                }
            }
        }
    };
    ctx.drawer.arm_escape(__scope, &side);
    side
}
