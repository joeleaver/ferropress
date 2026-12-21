//! The Widgets screen (`View::Widgets`, Appearance → Widgets): pick one of the
//! theme's widget areas, then add, remove, reorder and edit the widgets in it.
//!
//! Every write goes straight to the server, one widget at a time, matching the
//! API's split contract: create, update (title + settings, precondition-checked by
//! `rev`), delete, and the ordering call that moves widgets within or between
//! areas. Each answer is authoritative and replaces the local rows. Only the open
//! editor holds unsaved state, and leaving it asks first.
//!
//! A write answered once the person has left the screen still reaches them: a
//! failure, and a Save's success, go to the app's [`Reports`] instead of the notice
//! (which shows only here), each naming the widget.
//!
//! Design: `design/widgets-mockup.html`. Pure logic (payloads, labels) lives in
//! [`model`]; the markup in [`view`].

mod model;
mod view;

use ferropress_form_view::{FormValues, OnPickMedia};
use ferropress_render_form::SettingRefs;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::reports::Reports;
use super::{AuthCtx, Load, View, api, confirm};
use model::{
    Step, first_area, kind_label, kind_of, move_body, opened_config, step_body, update_body,
    widget_name, widget_outcome,
};

pub(super) use view::widgets_view;

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct WidgetsScreen {
    load: Signal<Load>,
    /// Bumped per board fetch, so a slow answer that a newer one overtook is dropped.
    generation: Signal<u64>,
    /// Bumped each time the screen is opened, so a write can tell whether the person
    /// is still on the visit it was made in.
    visit: Signal<u64>,
    /// A board fetch is in flight.
    fetching: Signal<bool>,
    areas: Signal<Vec<api::WidgetAreaRow>>,
    widgets: Signal<Vec<api::WidgetRow>>,
    kinds: Signal<Vec<api::WidgetKind>>,
    refs: Signal<SettingRefs>,
    /// The area being shown.
    current: Signal<String>,
    /// The widget whose editor is open.
    open_id: Signal<Option<u64>>,
    /// The open widget's row as it was when the editor opened: the save's `rev`
    /// precondition and the "changed?" baseline. Rows in `widgets` may be refreshed
    /// (a reorder, a refetch) while the editor is open; this is not.
    edit_base: Signal<Option<api::WidgetRow>>,
    edit_title: Signal<String>,
    edit_values: Signal<Option<FormValues>>,
    edit_area: Signal<String>,
    /// The open editor has changes not yet saved.
    pub(super) dirty: Signal<bool>,
    /// A write is in flight; further writes wait for it.
    busy: Signal<bool>,
    on_pick_media: Signal<OnPickMedia>,
    notice: Signal<String>,
    view: Signal<View>,
    /// Where an answer goes once the person has left the screen.
    reports: Reports,
    auth: AuthCtx,
}

impl WidgetsScreen {
    pub(super) fn new(
        notice: Signal<String>,
        view: Signal<View>,
        reports: Reports,
        auth: AuthCtx,
        on_pick_media: Signal<OnPickMedia>,
    ) -> Self {
        WidgetsScreen {
            load: Signal::new(Load::Loading),
            generation: Signal::new(0),
            visit: Signal::new(0),
            fetching: Signal::new(false),
            areas: Signal::new(Vec::new()),
            widgets: Signal::new(Vec::new()),
            kinds: Signal::new(Vec::new()),
            refs: Signal::new(SettingRefs::default()),
            current: Signal::new(String::new()),
            open_id: Signal::new(None),
            edit_base: Signal::new(None),
            edit_title: Signal::new(String::new()),
            edit_values: Signal::new(None),
            edit_area: Signal::new(String::new()),
            dirty: Signal::new(false),
            busy: Signal::new(false),
            on_pick_media,
            notice,
            view,
            reports,
            auth,
        }
    }

    /// Show the screen, freshly fetched, with no editor open.
    pub(super) fn open(self) {
        self.notice.set(String::new());
        self.close_editor();
        self.visit.update(|v| *v += 1);
        self.view.set(View::Widgets);
        self.load.set(Load::Loading);
        self.reload();
    }

    /// Whether the user may leave the screen (or the open editor): yes when nothing
    /// is unsaved, else only once they agree to discard it.
    pub(super) fn may_leave(self) -> bool {
        !self.dirty.get() || confirm("Discard your unsaved changes to this widget?")
    }

    /// Fetch the whole board and show it. Keeps the current area when it still exists.
    fn reload(self) {
        self.generation.update(|g| *g += 1);
        let generation = self.generation.get();
        self.fetching.set(true);
        spawn_local(async move {
            let result = api::get_widgets().await;
            if !self.load.is_alive() || self.generation.get() != generation {
                return;
            }
            self.fetching.set(false);
            match result {
                Ok(board) => {
                    let keep = self.current.get();
                    if !board.areas.iter().any(|a| a.key == keep) {
                        self.current.set(first_area(&board.areas));
                    }
                    if let Some(id) = self.open_id.get()
                        && !board.widgets.iter().any(|w| w.id == id)
                    {
                        self.close_editor();
                    }
                    self.areas.set(board.areas);
                    self.widgets.set(board.widgets);
                    self.kinds.set(board.kinds);
                    self.refs.set(board.refs);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.load.set(Load::Error);
                    if self.view.get() == View::Widgets {
                        self.notice.set(e);
                    }
                }
            }
        });
    }

    /// Show area `key` (asking first if the open editor has unsaved changes).
    fn select_area(self, key: String) {
        if self.current.get() == key || !self.may_leave() {
            return;
        }
        self.close_editor();
        self.current.set(key);
    }

    /// Cancel: close the editor, dropping its changes.
    fn cancel_edit(self) {
        self.close_editor();
    }

    fn close_editor(self) {
        self.open_id.set(None);
        self.edit_base.set(None);
        self.edit_values.set(None);
        self.dirty.set(false);
    }

    /// Open widget `id`'s editor, seeded from its stored row; or close it if it is
    /// the one open.
    fn toggle_editor(self, id: u64) {
        if !self.may_leave() {
            return;
        }
        if self.open_id.get() == Some(id) {
            self.close_editor();
            return;
        }
        self.close_editor();
        let Some(row) = self
            .widgets
            .with(|ws| ws.iter().find(|w| w.id == id).cloned())
        else {
            return;
        };
        self.seed_editor(&row);
    }

    fn seed_editor(self, row: &api::WidgetRow) {
        self.edit_title.set(row.title.clone());
        self.edit_area.set(row.area.clone());
        self.edit_values.set(Some(FormValues::new(opened_config(
            kind_of(&self.kinds.get(), &row.kind),
            &row.config,
        ))));
        self.dirty.set(false);
        self.edit_base.set(Some(row.clone()));
        self.open_id.set(Some(row.id));
    }

    /// A write succeeded and its answer is now in `widgets`. A board fetch still in
    /// flight may have been answered before this write and would put older rows back,
    /// so it is replaced by a fresh one (still wanted: whatever asked for it).
    fn applied(self) {
        if self.fetching.get() {
            self.reload();
        }
    }

    /// Start a write, unless one is already in flight.
    fn begin(self) -> bool {
        if self.busy.get() {
            return false;
        }
        self.busy.set(true);
        self.notice.set(String::new());
        true
    }

    /// A write failed: say why (`what` names the widget and what didn't happen to it):
    /// in the notice while the screen shows, else as a report, as the notice shows only
    /// here. A refused move most likely means the board changed elsewhere, so `refetch`
    /// shows the board as it now stands.
    fn failed(self, err: api::ApiError, visit: u64, what: &str, refetch: bool) {
        match err {
            api::ApiError::Unauthorized => self.auth.session_expired(),
            api::ApiError::Message(e) => {
                let text = format!("{what}: {e}");
                if self.on_screen(visit) {
                    self.notice.set(text);
                } else {
                    self.reports.failed(text);
                }
                if refetch {
                    self.reload();
                }
            }
        }
    }

    /// Whether the person is still on the screen's visit `visit`: not left, nor left
    /// and come back (which reopens the board afresh, with no editor open).
    fn on_screen(self, visit: u64) -> bool {
        self.view.get() == View::Widgets && self.visit.get() == visit
    }

    /// A write made in visit `visit` went through (`what`: "was moved"): once the
    /// person has left that visit, nothing on screen shows it, so say so.
    fn succeeded(self, visit: u64, name: &str, what: &str) {
        if !self.on_screen(visit) {
            self.reports
                .done(format!("{}.", widget_outcome(name, what)));
        }
    }

    /// The name of widget `id` as the screen shows it, if it is on the board.
    fn name_of(self, id: u64) -> Option<String> {
        self.widgets.with(|ws| {
            ws.iter()
                .find(|w| w.id == id)
                .map(|w| widget_name(&self.kinds.get(), w))
        })
    }

    /// Add a widget of `kind` to the end of the current area and open its editor.
    fn add(self, kind: String) {
        if !self.may_leave() || !self.begin() {
            return;
        }
        self.close_editor();
        let area = self.current.get();
        let name = kind_label(&self.kinds.get(), &kind);
        let visit = self.visit.get();
        spawn_local(async move {
            let result = api::create_widget(&area, &kind).await;
            if !self.busy.is_alive() {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(row) => {
                    self.applied();
                    self.widgets.update(|ws| ws.push(row.clone()));
                    if self.on_screen(visit) && self.current.get() == row.area {
                        self.seed_editor(&row);
                    }
                    self.succeeded(visit, &name, "was added");
                }
                Err(e) => self.failed(e, visit, &widget_outcome(&name, "was not added"), true),
            }
        });
    }

    /// Delete widget `id`, after the user confirms.
    fn remove(self, id: u64) {
        let Some(name) = self.name_of(id) else {
            return;
        };
        if !confirm(&format!(
            "Remove \u{201c}{name}\u{201d}? Its settings are deleted too. To keep them, \
             move it to Inactive instead."
        )) || !self.begin()
        {
            return;
        }
        let visit = self.visit.get();
        spawn_local(async move {
            let result = api::delete_widget(id).await;
            if !self.busy.is_alive() {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(()) => {
                    self.applied();
                    self.widgets.update(|ws| ws.retain(|w| w.id != id));
                    if self.open_id.get() == Some(id) {
                        self.close_editor();
                    }
                    self.succeeded(visit, &name, "was removed");
                }
                Err(e) => self.failed(e, visit, &widget_outcome(&name, "was not removed"), true),
            }
        });
    }

    /// Move widget `id` one place up or down in the current area.
    fn step(self, id: u64, step: Step) {
        let Some(body) = self
            .widgets
            .with(|ws| step_body(ws, &self.current.get(), id, step))
        else {
            return;
        };
        let Some(name) = self.name_of(id) else {
            return;
        };
        if !self.begin() {
            return;
        }
        let visit = self.visit.get();
        spawn_local(async move {
            let result = api::order_widgets(&body).await;
            if !self.busy.is_alive() {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(rows) => {
                    self.applied();
                    self.widgets.set(rows);
                    self.succeeded(visit, &name, "was moved");
                }
                Err(e) => self.failed(e, visit, &widget_outcome(&name, "was not moved"), true),
            }
        });
    }

    /// Save the open editor: its title and settings when changed, then its area when
    /// a different one was picked. The editor closes once everything is saved.
    fn save(self) {
        let Some(id) = self.open_id.get() else {
            return;
        };
        let Some(base) = self.edit_base.get() else {
            return;
        };
        let Some(values) = self.edit_values.get() else {
            return;
        };
        if !self.begin() {
            return;
        }
        let title = self.edit_title.get().trim().to_owned();
        let kinds = self.kinds.get();
        let name = widget_name(&kinds, &base);
        let visit = self.visit.get();
        let config = values.snapshot();
        let to_area = self.edit_area.get();
        spawn_local(async move {
            if let Some(body) = update_body(&base, kind_of(&kinds, &base.kind), &title, &config) {
                let result = api::update_widget(id, &body).await;
                if !self.busy.is_alive() {
                    return;
                }
                match result {
                    Ok(saved) => {
                        self.applied();
                        self.widgets.update(|ws| {
                            ws.iter_mut()
                                .filter(|w| w.id == id)
                                .for_each(|w| *w = saved.clone())
                        });
                    }
                    Err(e) => {
                        // The editor stays open with the user's text: nothing is lost.
                        self.busy.set(false);
                        return self.failed(
                            e,
                            visit,
                            &widget_outcome(&name, "was not saved"),
                            false,
                        );
                    }
                }
            }
            if let Some(body) = self.widgets.with(|ws| move_body(ws, id, &to_area)) {
                let result = api::order_widgets(&body).await;
                if !self.busy.is_alive() {
                    return;
                }
                match result {
                    Ok(rows) => {
                        self.applied();
                        self.widgets.set(rows);
                    }
                    Err(e) => {
                        self.busy.set(false);
                        // Only the editor this save came from: on a later visit an
                        // editor open now is another one, holding newer typing.
                        if self.on_screen(visit) {
                            self.close_editor();
                        }
                        return self.failed(
                            e,
                            visit,
                            &widget_outcome(&name, "was saved but not moved"),
                            true,
                        );
                    }
                }
            }
            self.busy.set(false);
            // Close the editor this save came from. On a later visit the same widget's
            // editor may be open again with newer typing: leave it.
            if self.on_screen(visit) && self.open_id.get() == Some(id) {
                self.close_editor();
            }
            // Saved after the person left: say so, as nothing here shows it.
            self.succeeded(visit, &name, "was saved");
        });
    }
}

#[cfg(test)]
mod tests {
    use ferropress_form_view::OnPickMedia;
    use rinch::prelude::Signal;

    use super::super::reports::Reports;
    use super::super::{AuthCtx, View};
    use super::{WidgetsScreen, api};
    use crate::api::UserDto;

    /// Issue #95: a write's answer shows inline only while the person is on the visit
    /// it was made in. Leaving, or leaving and coming back (a fresh board, no editor
    /// open), sends it to the reports instead.
    #[test]
    fn a_write_is_on_screen_only_for_its_own_visit() {
        let auth = AuthCtx::default();
        let screen = WidgetsScreen::new(
            Signal::new(String::new()),
            auth.view,
            Reports::default(),
            auth,
            Signal::new(OnPickMedia::new(|_| {})),
        );
        screen.visit.update(|v| *v += 1);
        screen.view.set(View::Widgets);
        let visit = screen.visit.get();
        assert!(screen.on_screen(visit));

        screen.view.set(View::List);
        assert!(!screen.on_screen(visit), "left Widgets");

        screen.visit.update(|v| *v += 1);
        screen.view.set(View::Widgets);
        assert!(!screen.on_screen(visit), "left and came back");
    }

    /// A write's refusal shows in the screen's notice on the visit it was made in, and
    /// goes to the reports, named, once that visit is over (it would otherwise land in
    /// a notice no screen shows).
    #[test]
    fn a_refusal_goes_inline_on_its_visit_and_to_the_reports_after() {
        let auth = AuthCtx::default();
        auth.me_user.set(Some(UserDto {
            id: 1,
            username: "admin".to_owned(),
            display_name: String::new(),
            role: "administrator".to_owned(),
        }));
        let reports = Reports::new(auth.me_user);
        let notice = Signal::new(String::new());
        let screen = WidgetsScreen::new(
            notice,
            auth.view,
            reports,
            auth,
            Signal::new(OnPickMedia::new(|_| {})),
        );
        screen.visit.update(|v| *v += 1);
        screen.view.set(View::Widgets);
        let visit = screen.visit.get();
        let refused = || api::ApiError::Message("stale".to_owned());

        screen.failed(
            refused(),
            visit,
            "\u{201c}About\u{201d} widget was not saved",
            false,
        );
        assert_eq!(
            notice.get(),
            "\u{201c}About\u{201d} widget was not saved: stale"
        );
        assert!(reports.shown().is_empty(), "shown on its own screen");

        notice.set(String::new());
        screen.view.set(View::List);
        screen.failed(
            refused(),
            visit,
            "\u{201c}About\u{201d} widget was not saved",
            false,
        );
        assert!(
            notice.get().is_empty(),
            "no notice for a screen that is gone"
        );
        let texts: Vec<String> = reports.shown().into_iter().map(|r| r.text).collect();
        assert_eq!(texts, ["\u{201c}About\u{201d} widget was not saved: stale"]);
    }
}
