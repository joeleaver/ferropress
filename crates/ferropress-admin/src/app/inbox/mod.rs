//! The submissions inbox (`View::Submissions`, Editor and up; `design/revamp/forms.html`,
//! `docs/design/forms.md` 3.3): what visitors sent through every form, or one, by
//! verdict (Inbox, Suspect, Spam), filtered by form, read state, days and a value
//! they typed; marked read, unread, spam or not spam, deleted, and exported as CSV or
//! JSON. One submission opens with its values under the labels they were sent with,
//! the checks' signals and its deliveries.
//!
//! Visitors wrote every value: the view shows them as text, never as markup. Pure rules
//! live in [`model`]; the markup in [`view`] and [`detail`].

mod detail;
mod model;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, Load, View, api, confirm};
use crate::api::{
    DeleteTarget, FormSummary, Mark, SaveError, SubmissionDetail, SubmissionFilter, SubmissionRow,
};
use model::Tab;

pub(super) use view::inbox_view;

/// The inbox's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct InboxScreen {
    /// Every form (not in the trash), for the form filter and the tabs' counts.
    forms: Signal<Vec<FormSummary>>,
    tab: Signal<Tab>,
    /// The form filter: a form's uuid, or every form.
    form: Signal<Option<String>>,
    /// Unread only, or read and unread.
    unread_only: Signal<bool>,
    /// The day filters as the date fields hold them (`YYYY-MM-DD`, or empty).
    from_day: Signal<String>,
    to_day: Signal<String>,
    /// The value to find, as typed, and as last applied.
    find: Signal<String>,
    found: Signal<String>,
    rows: Signal<Vec<SubmissionRow>>,
    next_cursor: Signal<Option<String>>,
    load: Signal<Load>,
    /// The rows ticked for a bulk action.
    selected: Signal<Vec<String>>,
    /// The submission open on its own, if one is.
    open: Signal<Option<SubmissionDetail>>,
    error: Signal<String>,
    done: Signal<String>,
    generation: Signal<u64>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl InboxScreen {
    pub(super) fn new(view: Signal<View>, auth: AuthCtx) -> Self {
        InboxScreen {
            forms: Signal::new(Vec::new()),
            tab: Signal::new(Tab::Inbox),
            form: Signal::new(None),
            unread_only: Signal::new(false),
            from_day: Signal::new(String::new()),
            to_day: Signal::new(String::new()),
            find: Signal::new(String::new()),
            found: Signal::new(String::new()),
            rows: Signal::new(Vec::new()),
            next_cursor: Signal::new(None),
            load: Signal::new(Load::Loading),
            selected: Signal::new(Vec::new()),
            open: Signal::new(None),
            error: Signal::new(String::new()),
            done: Signal::new(String::new()),
            generation: Signal::new(0),
            view,
            auth,
        }
    }

    /// Show the inbox, of the form `form` or of every form, from its first page.
    pub(super) fn open_for(self, form: Option<String>) {
        self.tab.set(Tab::Inbox);
        self.form.set(form);
        self.unread_only.set(false);
        self.from_day.set(String::new());
        self.to_day.set(String::new());
        self.find.set(String::new());
        self.found.set(String::new());
        self.done.set(String::new());
        self.view.set(View::Submissions);
        self.reload();
    }

    /// The filter the inbox shows now.
    fn filter(self) -> SubmissionFilter {
        let offset = -(js_sys::Date::new_0().get_timezone_offset() as i32);
        let found = self.found.get();
        SubmissionFilter {
            form: self.form.get(),
            verdict: Some(self.tab.get().verdict()),
            read: self.unread_only.get().then_some(false),
            from: model::day_bound(&self.from_day.get(), offset, false),
            to: model::day_bound(&self.to_day.get(), offset, true),
            q: (!found.trim().is_empty()).then(|| found.trim().to_owned()),
        }
    }

    /// Read the forms and the first page again, back on the list.
    fn reload(self) {
        self.generation.update(|g| *g += 1);
        self.open.set(None);
        self.selected.set(Vec::new());
        self.error.set(String::new());
        self.rows.set(Vec::new());
        self.next_cursor.set(None);
        self.load.set(Load::Loading);
        let generation = self.generation.get();
        let filter = self.filter();
        spawn_local(async move {
            let (forms, page) = (
                api::list_forms(false).await,
                api::list_submissions(&filter, None).await,
            );
            if !self.rows.is_alive() || self.generation.get() != generation {
                return;
            }
            match forms.and_then(|f| page.map(|p| (f, p))) {
                Ok((forms, page)) => {
                    self.forms.set(forms);
                    self.rows.set(page.submissions);
                    self.next_cursor.set(page.next_cursor);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.error.set(e);
                    self.load.set(Load::Error);
                }
            }
        });
    }

    /// Change a filter, then read from the first page.
    fn refilter(self, change: impl FnOnce()) {
        change();
        self.done.set(String::new());
        self.reload();
    }

    /// The next page, under the rows shown.
    fn more(self) {
        let Some(cursor) = self.next_cursor.get() else {
            return;
        };
        self.next_cursor.set(None);
        let generation = self.generation.get();
        let filter = self.filter();
        spawn_local(async move {
            let page = api::list_submissions(&filter, Some(&cursor)).await;
            if !self.rows.is_alive() || self.generation.get() != generation {
                return;
            }
            match page {
                Ok(page) => {
                    self.rows.update(|rows| rows.extend(page.submissions));
                    self.next_cursor.set(page.next_cursor);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.next_cursor.set(Some(cursor));
                    self.error.set(e);
                }
            }
        });
    }

    fn toggle(self, uuid: &str) {
        self.selected.update(|s| {
            if let Some(i) = s.iter().position(|u| u == uuid) {
                s.remove(i);
            } else {
                s.push(uuid.to_owned());
            }
        });
    }

    fn toggle_all(self) {
        let all: Vec<String> = self
            .rows
            .with(|r| r.iter().map(|r| r.uuid.clone()).collect());
        if self.selected.with(|s| s.len() == all.len()) {
            self.selected.set(Vec::new());
        } else {
            self.selected.set(all);
        }
    }

    /// Run a write, then report `done` and read again (or, from one submission,
    /// `after` it).
    fn write(
        self,
        write: impl Future<Output = Result<usize, SaveError>> + 'static,
        done: impl FnOnce(usize) -> String + 'static,
        back_to_list: bool,
    ) {
        self.error.set(String::new());
        let generation = self.generation.get();
        spawn_local(async move {
            let result = write.await;
            if !self.rows.is_alive() || self.generation.get() != generation {
                return;
            }
            match result {
                Ok(n) => {
                    let line = done(n);
                    if back_to_list || self.open.with(Option::is_none) {
                        self.reload();
                    } else if let Some(uuid) =
                        self.open.with(|o| o.as_ref().map(|d| d.row.uuid.clone()))
                    {
                        self.show(uuid, false);
                    }
                    self.done.set(line);
                }
                Err(SaveError::Unauthorized) => self.auth.session_expired(),
                Err(SaveError::Rejected(r)) => self.error.set(r.message),
            }
        });
    }

    /// Mark the ticked rows.
    fn mark_selected(self, mark: Mark) {
        let uuids = self.selected.get();
        if uuids.is_empty() {
            return;
        }
        self.write(
            async move { api::mark_submissions(&uuids, mark).await },
            move |n| format!("{} {}.", subs(n), mark_done(mark)),
            true,
        );
    }

    /// Delete the ticked rows, once asked.
    fn delete_selected(self) {
        let uuids = self.selected.get();
        if uuids.is_empty()
            || !confirm(&format!(
                "Delete {} for good? This can\u{2019}t be undone.",
                subs(uuids.len())
            ))
        {
            return;
        }
        self.write(
            async move { api::delete_submissions(&DeleteTarget::Named(uuids)).await },
            |n| format!("{} deleted.", subs(n)),
            true,
        );
    }

    /// Delete every submission the filters match, loaded or not, once asked.
    fn delete_matching(self) {
        let filter = self.filter();
        if !confirm(
            "Delete every submission these filters match, the ones not loaded yet too? \
             Export them first if you need them. This can\u{2019}t be undone.",
        ) {
            return;
        }
        self.write(
            async move { api::delete_submissions(&DeleteTarget::Matching(filter)).await },
            |n| format!("{} deleted.", subs(n)),
            true,
        );
    }

    /// Open one submission, marking it read when `mark_read` and it isn't.
    fn show(self, uuid: String, mark_read: bool) {
        self.error.set(String::new());
        self.done.set(String::new());
        let generation = self.generation.get();
        spawn_local(async move {
            let detail = api::get_submission(&uuid).await;
            if !self.rows.is_alive() || self.generation.get() != generation {
                return;
            }
            match detail {
                Ok(mut detail) => {
                    if mark_read && !detail.row.read {
                        // Opening reads it; a failure leaves it unread, as shown.
                        if api::mark_submissions(std::slice::from_ref(&uuid), Mark::Read)
                            .await
                            .is_ok()
                        {
                            detail.row.read = true;
                            self.rows.update(|rows| {
                                if let Some(r) = rows.iter_mut().find(|r| r.uuid == uuid) {
                                    r.read = true;
                                }
                            });
                        }
                    }
                    if self.generation.get() == generation {
                        self.open.set(Some(detail));
                    }
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => self.error.set(e),
            }
        });
    }

    /// Back from one submission to the list, as it was.
    fn close(self) {
        self.open.set(None);
        self.done.set(String::new());
        self.error.set(String::new());
    }

    /// Mark the open submission.
    fn mark_open(self, mark: Mark) {
        let Some(uuid) = self.open.with(|o| o.as_ref().map(|d| d.row.uuid.clone())) else {
            return;
        };
        // Spam and not spam move it to another tab: back to the list then.
        let leaves = matches!(mark, Mark::Spam | Mark::NotSpam);
        self.write(
            async move { api::mark_submissions(&[uuid], mark).await },
            move |_| format!("Marked {}.", mark_word(mark)),
            leaves,
        );
    }

    fn delete_open(self) {
        let Some(uuid) = self.open.with(|o| o.as_ref().map(|d| d.row.uuid.clone())) else {
            return;
        };
        if !confirm("Delete this submission for good? This can\u{2019}t be undone.") {
            return;
        }
        self.write(
            async move { api::delete_submissions(&DeleteTarget::Named(vec![uuid])).await },
            |_| "The submission is deleted.".to_owned(),
            true,
        );
    }
}

/// `n` submissions, in words.
fn subs(n: usize) -> String {
    if n == 1 {
        "1 submission".to_owned()
    } else {
        format!("{n} submissions")
    }
}

fn mark_word(mark: Mark) -> &'static str {
    match mark {
        Mark::Read => "read",
        Mark::Unread => "unread",
        Mark::Spam => "spam",
        Mark::NotSpam => "not spam",
    }
}

/// The report after a bulk mark: "3 submissions marked read".
fn mark_done(mark: Mark) -> String {
    format!("marked {}", mark_word(mark))
}
