//! The admin top nav bar, shown on every signed-in view: the brand, one entry
//! per screen (from [`nav::nav_entries`]), the signed-in user and "Sign out".
//! The entry for the screen showing is marked active (`is-active` +
//! `aria-current="page"`), nested views included (see [`nav::active_target`]).
//!
//! Leaving a view through the nav runs the same guard as that view's own back
//! button: an unsaved menu or term asks first, and the post editor commits any
//! half-typed tag before it is torn down.

use rinch::prelude::*;
use rinch::reactive::{Effect, untracked};
use wasm_bindgen_futures::spawn_local;

use super::comments::CommentsScreen;
use super::media_library::MediaScreen;
use super::nav::{self, NavTarget, Route};
use super::plugins::PluginsScreen;
use super::profile::ProfileScreen;
use super::redirects::RedirectsScreen;
use super::settings::SettingsScreen;
use super::terms_list::open_terms_view;
use super::themes::{ThemeRoute, ThemesScreen, forget_address};
use super::users::UsersScreen;
use super::widgets::WidgetsScreen;
use super::{
    AuthCtx, EntityKind, Load, MenuCtx, TermsCtx, TermsViewCtx, View, api, avatar_initial,
    before_leaving_editor, display_name, is_editor_plus, menu_editor_may_leave, open_menus,
    open_pages_list, open_posts_list, term_editor_may_leave,
};
use crate::api::{PostSummary, UserDto};

/// Every signal the nav reads or a nav click drives. All `Copy`, like the
/// other context bundles.
#[derive(Clone, Copy)]
pub(super) struct NavCtx {
    pub(super) view: Signal<View>,
    pub(super) kind: Signal<EntityKind>,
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
    pub(super) users: UsersScreen,
    pub(super) redirects: RedirectsScreen,
    pub(super) profile: ProfileScreen,
    pub(super) plugins: PluginsScreen,
    pub(super) settings: SettingsScreen,
    pub(super) themes: ThemesScreen,
}

/// Run the showing view's leave guard. `false` means the user chose to stay.
fn leave_current_view(ctx: NavCtx) -> bool {
    match ctx.view.get() {
        View::Editor => {
            before_leaving_editor(ctx.kind, ctx.terms);
            true
        }
        View::MenuEditor => menu_editor_may_leave(ctx.menu),
        View::TermEditor => term_editor_may_leave(ctx.terms_view),
        View::Widgets => ctx.widgets.may_leave(),
        View::Users => ctx.users.may_leave(),
        View::Redirects => ctx.redirects.may_leave(),
        View::Profile => ctx.profile.may_leave(),
        View::Themes => ctx.themes.may_leave(),
        _ => true,
    }
}

/// Leave the showing view for your profile (your name in the bar).
fn open_profile(ctx: NavCtx) {
    if ctx.view.get() == View::Profile || !leave_current_view(ctx) {
        return;
    }
    forget_address();
    ctx.editor_session.update(|g| *g += 1);
    ctx.profile.open();
}

/// Open `target`, after the showing view agrees to be left.
fn go(ctx: NavCtx, target: NavTarget) {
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
        NavTarget::Posts => open_posts_list(
            ctx.kind,
            ctx.posts,
            ctx.list_state,
            ctx.terms,
            ctx.notice,
            ctx.view,
            ctx.auth,
        ),
        NavTarget::Pages => open_pages_list(
            ctx.kind,
            ctx.page_list,
            ctx.list_state,
            ctx.templates,
            ctx.notice,
            ctx.view,
            ctx.auth,
        ),
        NavTarget::Taxonomy(key) => {
            ctx.terms_view.active_taxonomy.set(key);
            open_terms_view(ctx.terms_view);
        }
        NavTarget::Taxonomies => open_terms_view(ctx.terms_view),
        NavTarget::Media => ctx.media.open(),
        NavTarget::Menus => open_menus(ctx.menu),
        NavTarget::Widgets => ctx.widgets.open(),
        NavTarget::Comments => ctx.comments.open(),
        NavTarget::Users => ctx.users.open(),
        NavTarget::Redirects => ctx.redirects.open(),
        NavTarget::Plugins => ctx.plugins.open(),
        NavTarget::Settings => ctx.settings.open_site(),
        NavTarget::Appearance => ctx.settings.open_appearance(),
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

/// The nav bar. Rendered once above the signed-in views.
#[component]
pub(super) fn admin_nav(ctx: NavCtx) -> NodeHandle {
    let entries = Memo::new(move || {
        nav::nav_entries(
            &ctx.me_user.get(),
            ctx.terms.vocab_load.get(),
            &ctx.terms.taxonomies.get(),
        )
    });
    let active = Memo::new(move || {
        nav::active_target(&Route {
            view: ctx.view.get(),
            kind: ctx.kind.get(),
            settings_target: &ctx.settings.target.get(),
            active_taxonomy: &ctx.terms_view.active_taxonomy.get(),
            edit_taxonomy: &ctx.terms_view.edit_taxonomy.get(),
        })
    });

    // The Comments entry's pending badge: fetched whenever the signed-in user changes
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

    rsx! {
        nav { class: "adminnav", aria-label: "Admin",
            div { class: "adminnav__bar",
                span { class: "masthead__brand",
                    span { class: "regmark", style: "font-size:1.05rem", "\u{2295}" }
                    "Ferropress"
                }
                div { class: "adminnav__entries",
                    for entry in entries.get() {
                        let lit_target = entry.target.clone();
                        let lit = Memo::new(move || nav::is_active(&lit_target, &active.get()));
                        let click_target = entry.target.clone();
                        let badged = entry.target == NavTarget::Comments;
                        button {
                            key: entry.key(),
                            class: move || if lit.get() { "adminnav__item is-active" } else { "adminnav__item" },
                            aria-current: move || if lit.get() { "page" } else { "false" },
                            onclick: move || go(ctx, click_target.clone()),
                            {entry.label.clone()}
                            if badged && comments.counts.get().pending > 0 {
                                span {
                                    class: "adminnav__badge",
                                    aria-label: move || format!("{} waiting", comments.counts.get().pending),
                                    {move || comments.counts.get().pending.to_string()}
                                }
                            }
                        }
                    }
                }
                span { class: "masthead__spacer" }
                // Your name opens your profile (display name, password).
                button {
                    class: move || if ctx.view.get() == View::Profile { "masthead__user is-active" } else { "masthead__user" },
                    title: "Your profile",
                    aria-current: move || if ctx.view.get() == View::Profile { "page" } else { "false" },
                    onclick: move || open_profile(ctx),
                    span { class: "masthead__avatar", {move || avatar_initial(&ctx.me_user.get())} }
                    {move || display_name(&ctx.me_user.get())}
                }
                button {
                    class: "btn btn--quiet",
                    onclick: move || sign_out(ctx),
                    "Sign out"
                }
            }
        }
    }
}
