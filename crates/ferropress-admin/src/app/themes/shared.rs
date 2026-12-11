//! What every theme screen shares: the address it is on, the theme it is about,
//! the guard against stale answers, how a failed request is shown, the masthead,
//! and the pieces of markup more than one screen draws (status letters, `+N −M`
//! deltas, the revision plate, the error box).

use rinch::prelude::*;
use rinch_code_editor::EditorTheme;

use super::super::modal::{close_on_escape, keep_focus_inside};
use super::super::settings::SettingsScreen;
use super::super::{AuthCtx, View, confirm, is_admin};
use super::diff_view::binary_sizes;
use super::files;
use super::patch;
use super::route::ThemeRoute;
use crate::api::UserDto;
use crate::api::themes::{self as api, BinaryDiff, ThemeError, ThemeErrorKind, ThemeSummary};

/// The state every theme screen reads. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct Ctx {
    /// The screen showing (the URL fragment follows it).
    pub(super) route: Signal<ThemeRoute>,
    /// Bumped on every move to a screen: an answer that lands after the user
    /// moved on compares its generation and touches nothing.
    pub(super) generation: Signal<u64>,
    /// The routed theme as the list last described it (`None` on the list, or
    /// before it has loaded).
    pub(super) summary: Signal<Option<ThemeSummary>>,
    /// The routed theme's name while it is a deleted theme (which the list no
    /// longer has, so [`Ctx::summary`] stays `None`): its history is shown read
    /// only, and the masthead links to no screen that edits it.
    pub(super) deleted: Signal<Option<String>>,
    /// How many summary reads have been asked for, and the newest one that
    /// was kept: an answer older than one already kept is dropped, so a slow
    /// read can't put back what a later one replaced.
    pub(super) summary_asked: Signal<u64>,
    pub(super) summary_kept: Signal<u64>,
    /// Whether the editor holds typed text not yet saved to the draft: the
    /// leave guard asks before dropping it.
    pub(super) unsaved: Signal<bool>,
    /// The code editor's colours for the system's scheme now.
    pub(super) scheme: Signal<EditorTheme>,
    pub(super) view: Signal<View>,
    pub(super) me_user: Signal<Option<UserDto>>,
    pub(super) auth: AuthCtx,
    /// Appearance (the theme's options), which the list's masthead leads back to.
    pub(super) settings: SettingsScreen,
}

impl Ctx {
    /// Whether the signed-in user may manage themes (the server's
    /// `ManageThemes`, which only Administrators hold).
    pub(super) fn allowed(self) -> bool {
        is_admin(&self.me_user.get())
    }

    /// The routed theme's id ("" on the list).
    pub(super) fn theme_id(self) -> String {
        self.route
            .with(|r| r.theme().unwrap_or_default().to_owned())
    }

    /// The routed theme's name (a deleted theme's too), or its id until the
    /// name has loaded.
    pub(super) fn theme_name(self) -> String {
        self.summary
            .with(|s| s.as_ref().map(|s| s.name.clone()))
            .or_else(|| self.deleted.get())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.theme_id())
    }

    /// Whether the routed theme is a deleted one.
    pub(super) fn is_deleted(self) -> bool {
        self.deleted.with(Option::is_some)
    }

    /// Whether the routed theme is store-owned: no folder, so its base is
    /// empty and there are no files to compare it against.
    pub(super) fn store_owned(self) -> bool {
        self.summary
            .with(|s| s.as_ref().is_some_and(ThemeSummary::store_owned))
    }

    /// Move to `route`. Writing the fragment fires `hashchange`, whose handler
    /// (`nav_bar::install_hash_routing`) runs the leave guard and shows the
    /// screen; going back and forward and pasted links take the same path.
    pub(super) fn go(self, route: ThemeRoute) {
        set_hash(&route.to_hash());
    }

    /// Whether leaving now would drop nothing, or the user agreed to drop it.
    pub(super) fn may_leave(self) -> bool {
        !self.unsaved.get()
            || confirm(
                "Some of your typing isn\u{2019}t saved to the draft yet. Leave and lose it?",
            )
    }

    /// Back to Appearance, the theme's options.
    pub(super) fn open_appearance(self) {
        if self.may_leave() {
            forget_address();
            self.settings.open_appearance();
        }
    }

    /// The generation now, for an answer to compare against later.
    pub(super) fn now(self) -> u64 {
        self.generation.get()
    }

    /// Whether an answer started at `generation` still belongs on screen.
    pub(super) fn current(self, generation: u64) -> bool {
        self.generation.is_alive() && self.generation.get() == generation
    }

    /// What to show for a failed request: `None` when the session ended (the
    /// login screen takes over), else the sentence to show.
    pub(super) fn failed(self, error: &ThemeError) -> Option<String> {
        if error.is_unauthorized() {
            self.auth.session_expired();
            None
        } else {
            Some(error.explained())
        }
    }

    /// Read the routed theme's summary from the list and keep it in
    /// [`Ctx::summary`]. A theme the list doesn't have is an error naming it.
    /// The answer is kept only while `id` is still the routed theme and no
    /// later read's answer has been kept already.
    pub(super) async fn fetch_summary(self, id: &str) -> Result<ThemeSummary, ThemeError> {
        let asked = self.summary_asked.get() + 1;
        self.summary_asked.set(asked);
        let themes = api::list_themes().await?;
        let summary = themes
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| no_such_theme(id))?;
        if self.summary_kept.is_alive()
            && keep_answer(asked, self.summary_kept.get(), id, &self.theme_id())
        {
            self.summary_kept.set(asked);
            self.summary.set(Some(summary.clone()));
        }
        Ok(summary)
    }
}

/// Whether a summary read, the `asked`-th, for theme `id` should replace what
/// is kept: it is newer than the read kept last, and `id` is still routed.
fn keep_answer(asked: u64, kept: u64, id: &str, routed: &str) -> bool {
    asked > kept && id == routed
}

/// The error for a theme id the list doesn't have (a stale link, a typo).
fn no_such_theme(id: &str) -> ThemeError {
    ThemeError {
        kind: ThemeErrorKind::NotFound,
        status: None,
        message: format!("There is no theme called \u{201C}{id}\u{201D} on this site."),
        field: None,
        problems: Vec::new(),
    }
}

/// Write the URL fragment (a history entry; fires `hashchange`).
pub(super) fn set_hash(hash: &str) {
    if let Some(location) = web_sys::window().map(|w| w.location())
        && location.hash().ok().as_deref() != Some(hash)
    {
        // Without a location there is no address to keep; the screen still
        // shows.
        let _ = location.set_hash(hash);
    }
}

/// The URL fragment now ("" when there is none).
pub(super) fn current_hash() -> String {
    web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .unwrap_or_default()
}

/// Leave the Themes section's address behind (a new history entry with no
/// fragment, so the back button returns to the theme screen), when the user
/// moves to another admin screen.
pub(crate) fn forget_address() {
    let Some(window) = web_sys::window() else {
        return;
    };
    if ThemeRoute::parse(&current_hash()).is_none() {
        return;
    }
    let location = window.location();
    let bare = format!(
        "{}{}",
        location.pathname().unwrap_or_default(),
        location.search().unwrap_or_default()
    );
    if let Ok(history) = window.history() {
        // pushState never fires hashchange, so this moves nothing on screen.
        let _ = history.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&bare));
    }
}

/// The masthead every theme screen opens with: the trail back to Appearance
/// and the list, where this screen is, and the links to the theme's other
/// screens.
#[component]
pub(super) fn theme_masthead(ctx: Ctx, here: &'static str, links: Vec<ThemeRoute>) -> NodeHandle {
    theme_masthead_over(__scope, ctx, here, links, None)
}

/// [`theme_masthead`] with a strip under its bar, inside the sticky header, so
/// the strip stays on screen directly under the bar (history's compare bar).
#[component]
pub(super) fn theme_masthead_over(
    ctx: Ctx,
    here: &'static str,
    links: Vec<ThemeRoute>,
    below: Option<NodeHandle>,
) -> NodeHandle {
    let link_buttons: Vec<NodeHandle> = links
        .into_iter()
        .map(|route| {
            let label = route_label(&route);
            rsx! {
                span { class: "masthead__link",
                    if offers_link(&route, ctx.store_owned(), ctx.is_deleted()) {
                        button { class: "btn btn--quiet", r#type: "button",
                            onclick: { let route = route.clone(); move || ctx.go(route.clone()) },
                            {label}
                        }
                    }
                }
            }
        })
        .collect();
    rsx! {
        header { class: "masthead",
            div { class: "masthead__bar",
                span { class: "masthead__here",
                    button { class: "masthead__crumb", r#type: "button",
                        onclick: move || ctx.open_appearance(),
                        "Appearance"
                    }
                    span { class: "masthead__slash", aria-hidden: "true", " / " }
                    button { class: "masthead__crumb", r#type: "button",
                        onclick: move || ctx.go(ThemeRoute::List),
                        "Theme editor"
                    }
                    span { class: "masthead__slash", aria-hidden: "true", " / " }
                    span { class: "masthead__crumb masthead__crumb--theme", {move || ctx.theme_name()} }
                    span { class: "masthead__slash", aria-hidden: "true", " / " }
                    b { {here} }
                }
                span { class: "masthead__spacer" }
                {link_buttons}
            }
            {below}
        }
    }
}

/// Whether the masthead links to `route`: to nothing on a deleted theme (its
/// history is read only, and every other screen edits it or reads its draft),
/// and not to "Modified against files" on a store-owned theme, which has no
/// files to be modified against.
fn offers_link(route: &ThemeRoute, store_owned: bool, deleted: bool) -> bool {
    !deleted && !(store_owned && matches!(route, ThemeRoute::Modified(_)))
}

/// What a masthead link to `route` says.
fn route_label(route: &ThemeRoute) -> &'static str {
    match route {
        ThemeRoute::List => "Themes",
        ThemeRoute::Edit(_) => "Edit",
        ThemeRoute::History(_) => "History",
        ThemeRoute::Modified(_) => "Modified against files",
        ThemeRoute::Conflicts(_) => "Conflicts",
        ThemeRoute::Export(_) => "Export",
    }
}

/// Arm a theme screen's dialog, mounted at `root` (a focusable `.dialog`) only
/// while it is open: Escape runs `cancel`, what its Cancel button does,
/// wherever the focus is; Tab and the focus stay inside it; and closing gives
/// the focus back to what opened it (`super::super::modal`).
pub(super) fn arm_dialog(scope: &mut RenderScope, root: &NodeHandle, cancel: impl Fn() + 'static) {
    close_on_escape(scope, root, || true, cancel);
    keep_focus_inside(scope, root);
}

/// A revision's number plate (`r36`), in the size `class` names.
#[component]
pub(super) fn plate(number: u64, class: &'static str) -> NodeHandle {
    rsx! {
        span { class: class, aria-label: format!("Revision {number}"),
            i { "r" }
            {number.to_string()}
        }
    }
}

/// A changed path's status letter (`M`, `A`, `D`).
#[component]
pub(super) fn change_letter(status: String) -> NodeHandle {
    let (letter, class) = files::change_mark(&status);
    rsx! { b { class: class, {letter} } }
}

/// A patch's `+N −M`, or for a file with no patch its sizes ("binary,
/// 184.0 KB → 96.0 KB").
#[component]
pub(super) fn delta(patch_text: Option<String>, binary: Option<BinaryDiff>) -> NodeHandle {
    match patch_text {
        Some(p) => {
            let (add, del) = patch::delta_text(&p);
            rsx! {
                span { class: "delta",
                    span { class: "add", {add} }
                    " "
                    span { class: "del", {del} }
                }
            }
        }
        None => {
            let sizes = binary_sizes(binary.as_ref());
            rsx! { span { class: "delta muted", {sizes} } }
        }
    }
}

/// The error box: what failed, why, and a button to try again.
#[component]
pub(super) fn error_box(
    title: &'static str,
    message: Signal<String>,
    retry: Callback,
) -> NodeHandle {
    rsx! {
        div { class: "errorbox", role: "alert",
            strong { {title} }
            p { {move || message.get()} }
            button { class: "btn btn--ghost btn--sm", r#type: "button",
                onclick: move || retry.invoke(),
                "Try again"
            }
        }
    }
}

/// The skeleton rows a list shows while it loads.
#[component]
pub(super) fn skeleton_rows(class: &'static str, label: &'static str) -> NodeHandle {
    let rows: Vec<NodeHandle> = ["60%", "50%", "55%"]
        .into_iter()
        .map(|width| {
            rsx! {
                div { class: class,
                    span { class: "skel", style: format!("width:{width}") }
                    span { class: "skel", style: "width:30%" }
                }
            }
        })
        .collect();
    rsx! {
        div { aria-busy: "true",
            p { class: "sr-only", role: "status", {label} }
            {rows}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::route::ThemeRoute;
    use super::{keep_answer, offers_link};

    #[test]
    fn a_store_owned_theme_has_no_link_to_modified_against_files() {
        let id = || "t".to_owned();
        assert!(!offers_link(&ThemeRoute::Modified(id()), true, false));
        assert!(offers_link(&ThemeRoute::Modified(id()), false, false));
        for route in [
            ThemeRoute::Edit(id()),
            ThemeRoute::History(id()),
            ThemeRoute::Export(id()),
        ] {
            assert!(offers_link(&route, true, false), "{route:?}");
        }
    }

    #[test]
    fn a_deleted_theme_links_to_no_other_screen() {
        let id = || "t".to_owned();
        for route in [
            ThemeRoute::Edit(id()),
            ThemeRoute::Modified(id()),
            ThemeRoute::Export(id()),
        ] {
            assert!(!offers_link(&route, true, true), "{route:?}");
        }
    }

    #[test]
    fn only_a_newer_answer_for_the_routed_theme_is_kept() {
        assert!(keep_answer(3, 2, "a", "a"));
        // A slower, older read lands after a newer one was kept.
        assert!(!keep_answer(2, 3, "a", "a"));
        // The user moved on to theme b before a's answer came.
        assert!(!keep_answer(4, 3, "a", "b"));
    }
}
