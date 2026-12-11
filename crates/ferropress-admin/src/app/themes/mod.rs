//! The Themes section (Appearance → Theme editor, Administrators only): the
//! theme list, and for each theme its editor, history, the files it changed
//! against its folder, a waiting deploy's conflicts, and the patch download.
//!
//! Every screen has an address in the URL fragment ([`route`]), so a reload,
//! the back button and a pasted link land on the same screen. Moving between
//! screens writes the fragment; one `hashchange` listener
//! (`nav_bar::install_hash_routing`) runs the leave guard and calls
//! [`ThemesScreen::show`].
//!
//! Only Administrators (the server's `ManageThemes`) see the section; anyone
//! else who opens one of its addresses is told they aren't allowed.
//!
//! Design: `docs/design/mockups/theme-editing/`. Each screen's own module
//! names its mockup; the rules each screen follows are plain data in a sibling
//! module, tested there.

mod colors;
mod conflicts;
mod delete;
mod diff_view;
mod editor;
mod export;
mod files;
mod fit;
mod fork;
mod history;
mod import;
mod list;
mod list_model;
mod modified;
mod patch;
mod route;
mod server_status;
mod shared;
mod side_by_side;
mod tabs;
#[cfg(test)]
mod test_dom;
mod three_way;
mod timeline;

use rinch::prelude::*;

use super::scheme::SchemeCtx;
use super::settings::SettingsScreen;
use super::{AuthCtx, View};
use crate::api::UserDto;
use conflicts::{ConflictsState, conflicts_view};
use editor::{EditorState, editor_view};
use export::{ExportState, export_view};
use history::{HistoryState, history_view};
use list::{ListState, list_view};
use modified::{ModifiedState, modified_view};
pub(super) use route::ThemeRoute;
use shared::Ctx;
pub(super) use shared::forget_address;

/// The section's state: where it is, and each screen's own. All `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ThemesScreen {
    ctx: Ctx,
    list: ListState,
    editor: EditorState,
    history: HistoryState,
    modified: ModifiedState,
    conflicts: ConflictsState,
    export: ExportState,
    /// The screen on display, which [`themes_view`] builds. It trails
    /// `ctx.route`: [`ThemesScreen::show`] takes the outgoing screen down
    /// before it opens the next one, and puts the next one up only once its
    /// state is open (see there).
    shown: Signal<Option<ThemeRoute>>,
    /// Where the section starts on the page, so it can fill the window below.
    top: Signal<f64>,
}

impl ThemesScreen {
    pub(super) fn new(
        view: Signal<View>,
        me_user: Signal<Option<UserDto>>,
        auth: AuthCtx,
        settings: SettingsScreen,
        scheme: SchemeCtx,
    ) -> Self {
        let ctx = Ctx {
            route: Signal::new(ThemeRoute::List),
            generation: Signal::new(0),
            summary: Signal::new(None),
            deleted: Signal::new(None),
            summary_asked: Signal::new(0),
            summary_kept: Signal::new(0),
            unsaved: Signal::new(false),
            scheme: colors::follow_scheme(scheme),
            view,
            me_user,
            auth,
            settings,
        };
        let editor = EditorState::new(ctx);
        ThemesScreen {
            ctx,
            list: ListState::new(ctx),
            editor,
            history: HistoryState::new(ctx),
            modified: ModifiedState::new(ctx),
            conflicts: ConflictsState::new(ctx, editor),
            export: ExportState::new(ctx),
            shown: Signal::new(None),
            top: fit::follow_top(fit::SECTION),
        }
    }

    /// Show `route`: the address follows, and the screen reads its data fresh.
    /// Someone who isn't an Administrator sees "not allowed" there instead.
    ///
    /// A move to another screen first takes the one on display down, so every
    /// editor on it gives its document back, and builds the next one only
    /// after its state is open. The screens share long-lived state (the
    /// editor's documents, the history viewer's), and rinch disposes a keyed
    /// row only after it has built its replacement: swapped in one step, the
    /// incoming screen would be built from the outgoing one's state and mount
    /// a `CodeEditor` with a document the outgoing editor still shows, which
    /// rinch-code-editor refuses with a panic (a fork from the history viewer,
    /// say: one theme's history to another's).
    pub(super) fn show(self, route: ThemeRoute) {
        let ctx = self.ctx;
        let replaces = self.shown.with(|shown| route.replaces(shown.as_ref()));
        if replaces {
            self.shown.set(None);
            // Inside a batch (a click handler, a polled future) the two writes to
            // `shown` would merge into one reconcile, which builds before it disposes:
            // run the take-down now, so the order holds wherever `show` is called from.
            rinch_core::flush_pending_effects();
        }
        ctx.generation.update(|g| *g += 1);
        if route.theme() != ctx.route.with(|r| r.theme().map(str::to_owned)).as_deref() {
            ctx.summary.set(None);
            ctx.deleted.set(None);
        }
        ctx.route.set(route.clone());
        shared::set_hash(&route.to_hash());
        if ctx.view.get() != View::Themes {
            ctx.view.set(View::Themes);
        }
        fit::measure_soon(fit::SECTION, self.top);
        if ctx.allowed() {
            match route.clone() {
                ThemeRoute::List => self.list.open(),
                ThemeRoute::Edit(id) => self.editor.open(id),
                ThemeRoute::History(id) => self.history.open(id),
                ThemeRoute::Modified(id) => self.modified.open(id),
                ThemeRoute::Conflicts(id) => self.conflicts.open(id),
                ThemeRoute::Export(id) => self.export.open(id),
            }
        }
        if self.shown.with(|shown| shown.as_ref() != Some(&route)) {
            self.shown.set(Some(route));
        }
    }

    /// The leave guard: true when nothing typed would be lost, or the user
    /// agreed to lose it (the editor then forgets it).
    pub(super) fn may_leave(self) -> bool {
        if !self.ctx.unsaved.get() {
            return true;
        }
        if self.ctx.may_leave() {
            self.editor.forget_typing();
            true
        } else {
            false
        }
    }

    /// The screen showing (or last shown).
    pub(super) fn route(self) -> ThemeRoute {
        self.ctx.route.get()
    }

    /// Put the showing screen's address back (a leave the user refused).
    pub(super) fn restore_address(self) {
        shared::set_hash(&self.ctx.route.with(ThemeRoute::to_hash));
    }

    /// Whether the editor holds typing not yet saved to the draft (for the
    /// tab-close guard).
    pub(super) fn unsaved(self) -> Signal<bool> {
        self.ctx.unsaved
    }

    /// After sign-in: open the screen the address names, if it names one of
    /// this section's. True when it did.
    pub(super) fn land(self) -> bool {
        match ThemeRoute::parse(&shared::current_hash()) {
            Some(route) => {
                self.show(route);
                true
            }
            None => false,
        }
    }
}

/// The section's view: the routed screen, inside the `.te` root its styles are
/// scoped to.
#[component]
pub(super) fn themes_view(screen: ThemesScreen) -> NodeHandle {
    let ctx = screen.ctx;
    let routes = Memo::new(move || screen.shown.get().into_iter().collect::<Vec<_>>());
    rsx! {
        // A press that misses the code editor takes the keyboard from it, so a
        // field clicked into gets what is typed (rinch-ce's documented remedy:
        // the nearest handler wins, so this fires only for presses that missed
        // every editor).
        div { class: "te", onmousedown: rinch_code_editor::blur_all,
            style: {move || fit::fill_below("min-height", screen.top.get())},
            if !ctx.allowed() {
                div { class: "notallowed",
                    div { class: "errorbox", role: "alert",
                        strong { "You aren\u{2019}t allowed to edit themes." }
                        p { "Only Administrators can open the theme editor. Ask one if a theme needs changing." }
                    }
                }
            } else {
                // Keyed on the address, so each move to a screen (or to another
                // theme's) builds it afresh, with that theme's links.
                for route in routes.get() {
                    div { key: route.to_hash(),
                        {screen_for(__scope, screen, route.clone())}
                    }
                }
            }
        }
    }
}

/// The screen `route` names.
#[component]
fn screen_for(screen: ThemesScreen, route: ThemeRoute) -> NodeHandle {
    match route {
        ThemeRoute::List => list_view(__scope, screen.list),
        ThemeRoute::Edit(_) => editor_view(__scope, screen.editor),
        ThemeRoute::History(_) => history_view(__scope, screen.history),
        ThemeRoute::Modified(_) => modified_view(__scope, screen.modified),
        ThemeRoute::Conflicts(_) => conflicts_view(__scope, screen.conflicts),
        ThemeRoute::Export(_) => export_view(__scope, screen.export),
    }
}
