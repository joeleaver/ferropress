//! The Forms screen (`View::Forms` and `View::FormEditor`, Editor and up;
//! `design/revamp/forms.html`, `docs/design/forms.md` 1.6 and 3.3): every form with
//! its status, submissions and where it shows, and the trash; and one form's editor,
//! where its body is written like a post's (its fields and submit button are cards in
//! the sheet) with its settings beside it.
//!
//! The form's body is written in the admin's one shared editor (the post editor's), so
//! its figures live in the one figure store that editor's history decides. Save puts
//! the form live, as it is: before a save that removes or retypes fields that already
//! have answers, the editor says so and asks. Pure rules live in [`model`]; the markup
//! in [`list_view`] and [`editor_view`].

mod editor_view;
mod list_view;
mod model;
mod settings_panel;

use ferropress_core::forms::{FormSettings, FormStatus};
use ferropress_editor_bridge as bridge;
use ferropress_editor_bridge::form_edit::{FieldType, field_types, new_field, new_submit};
use rinch::prelude::*;
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::DocNode;
use rinch_web::EditorHandle;
use wasm_bindgen_futures::spawn_local;

use super::form_choices::FormBody;
use super::inbox::InboxScreen;
use super::media_picker::Picker;
use super::{AuthCtx, Load, View, api, confirm, figure_store};
use crate::api::{CreateFormBody, FormDetail, FormMove, FormSummary, SaveError, SaveFormBody};
use model::SettingsForm;

pub(super) use editor_view::form_editor_view;
pub(super) use list_view::forms_view;

/// The list's tabs.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    All,
    Trash,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct FormsScreen {
    forms: Signal<Vec<FormSummary>>,
    trash: Signal<Vec<FormSummary>>,
    load: Signal<Load>,
    tab: Signal<Tab>,
    /// The list's or the editor's last refusal.
    error: Signal<String>,
    /// A one-line report of the last write ("Moved to the trash.", …).
    done: Signal<String>,
    /// Bumped whenever the screen moves on, so an answer that lands after it touches
    /// nothing.
    generation: Signal<u64>,
    /// The open form as last saved; `None` for a new one not yet saved.
    saved: Signal<Option<FormDetail>>,
    title: Signal<String>,
    status: Signal<FormStatus>,
    settings: Signal<SettingsForm>,
    /// The sheet as last loaded or saved, for the unsaved-changes check.
    sheet: Signal<Option<DocNode>>,
    /// The field names of the form as saved, for the cards.
    body: FormBody,
    panel: Signal<bool>,
    saving: Signal<bool>,
    editor: Signal<EditorHandle>,
    editor_session: Signal<u64>,
    picker: Picker,
    inbox: InboxScreen,
    view: Signal<View>,
    auth: AuthCtx,
}

impl FormsScreen {
    pub(super) fn new(
        editor: Signal<EditorHandle>,
        editor_session: Signal<u64>,
        picker: Picker,
        inbox: InboxScreen,
        view: Signal<View>,
        auth: AuthCtx,
    ) -> Self {
        FormsScreen {
            forms: Signal::new(Vec::new()),
            trash: Signal::new(Vec::new()),
            load: Signal::new(Load::Loading),
            tab: Signal::new(Tab::All),
            error: Signal::new(String::new()),
            done: Signal::new(String::new()),
            generation: Signal::new(0),
            saved: Signal::new(None),
            title: Signal::new(String::new()),
            status: Signal::new(FormStatus::Open),
            settings: Signal::new(SettingsForm::of(&FormSettings::default())),
            sheet: Signal::new(None),
            body: FormBody {
                saved: Signal::new(Vec::new()),
            },
            panel: Signal::new(true),
            saving: Signal::new(false),
            editor,
            editor_session,
            picker,
            inbox,
            view,
            auth,
        }
    }

    /// Show the list, fresh from the server.
    pub(super) fn open(self) {
        self.moved_on();
        self.tab.set(Tab::All);
        self.view.set(View::Forms);
        self.reload();
    }

    /// Whether the open form has changes not saved.
    fn is_dirty(self) -> bool {
        if self.view.get() != View::FormEditor {
            return false;
        }
        let saved_settings = self
            .saved
            .with(|s| s.as_ref().map(|d| d.settings.clone()).unwrap_or_default());
        let fields_differ = self.saved.with(|s| match s {
            Some(d) => {
                self.title.get() != d.summary.title
                    || self.status.get() != d.summary.status
                    || self.settings.get() != SettingsForm::of(&saved_settings)
            }
            None => true,
        });
        fields_differ || self.editor.get().doc().to_doc().ok() != self.sheet.get()
    }

    /// The leave guard (nav, back): `false` means the user chose to stay.
    pub(super) fn may_leave(self) -> bool {
        !self.is_dirty()
            || confirm("Leave this form? The changes you haven\u{2019}t saved are lost.")
    }

    fn moved_on(self) {
        self.generation.update(|g| *g += 1);
        self.error.set(String::new());
        self.done.set(String::new());
        self.saving.set(false);
    }

    fn show_tab(self, tab: Tab) {
        self.done.set(String::new());
        self.tab.set(tab);
    }

    /// Read both lists again.
    fn reload(self) {
        self.load.set(Load::Loading);
        let generation = self.generation.get();
        spawn_local(async move {
            let (forms, trash) = (api::list_forms(false).await, api::list_forms(true).await);
            if !self.forms.is_alive() || self.generation.get() != generation {
                return;
            }
            match forms.and_then(|f| trash.map(|t| (f, t))) {
                Ok((forms, trash)) => {
                    self.forms.set(forms);
                    self.trash.set(trash);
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

    /// Back to the list, if the open form may be left.
    fn back_to_list(self) {
        if self.may_leave() {
            self.open();
        }
    }

    /// Load `body` (block-tree JSON) into the shared editor as a new document.
    fn load_sheet(self, body: &serde_json::Value) -> Result<(), String> {
        self.editor_session.update(|g| *g += 1);
        let schema = Schema::starter_kit();
        let handle = self.editor.get();
        let node =
            figure_store::with(|figures| bridge::block_tree_json_to_node(&schema, body, figures))
                .map_err(|e| e.to_string())?;
        handle.load_doc(node);
        // A load starts a new history: the last document's figures can go.
        figure_store::collect_now();
        self.sheet.set(handle.doc().to_doc().ok());
        Ok(())
    }

    /// Show `detail` in the editor.
    fn seed(self, detail: FormDetail) -> Result<(), String> {
        self.title.set(detail.summary.title.clone());
        self.status.set(detail.summary.status);
        self.settings.set(SettingsForm::of(&detail.settings));
        self.body.saved.set(saved_names(&detail.body));
        let loaded = self.load_sheet(&detail.body);
        self.saved.set(Some(detail));
        loaded
    }

    /// A new form, unsaved: an email field, a message field and a Send button.
    fn start_new(self) {
        if !self.may_leave() {
            return;
        }
        self.moved_on();
        let email = new_field(FieldType::Email, &[]);
        let message = new_field(FieldType::Textarea, &["email".to_owned()]);
        let body = serde_json::json!({
            "schema_version": 1,
            "blocks": [email, message, new_submit()],
        });
        self.saved.set(None);
        self.title.set(String::new());
        self.status.set(FormStatus::Open);
        self.settings
            .set(SettingsForm::of(&FormSettings::default()));
        self.body.saved.set(Vec::new());
        if let Err(e) = self.load_sheet(&body) {
            self.error.set(e);
        }
        self.view.set(View::FormEditor);
    }

    /// Open the form `uuid` in the editor (from the list, or a post's embed card).
    pub(super) fn edit(self, uuid: String) {
        self.moved_on();
        let generation = self.generation.get();
        spawn_local(async move {
            let result = api::get_form(&uuid).await;
            if !self.forms.is_alive() || self.generation.get() != generation {
                return;
            }
            match result {
                Ok(detail) => {
                    if let Err(e) = self.seed(detail) {
                        self.error.set(format!(
                            "This form holds content the editor couldn\u{2019}t load ({e})."
                        ));
                    }
                    self.view.set(View::FormEditor);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => self.error.set(e),
            }
        });
    }

    /// Save the open form: create it, or write what changed against its revision.
    fn save(self) {
        if self.saving.get() {
            return;
        }
        let title = self.title.get().trim().to_owned();
        if title.is_empty() {
            self.error.set("Give the form a title.".to_owned());
            return;
        }
        let node = self.editor.get().doc();
        let body = match figure_store::with(|f| bridge::node_to_block_tree_json(&node, f)) {
            Ok(body) => body,
            Err(e) => {
                self.error
                    .set(format!("Couldn\u{2019}t prepare the form to save: {e}"));
                return;
            }
        };
        let saved = self.saved.get();
        let base = saved
            .as_ref()
            .map(|d| d.settings.clone())
            .unwrap_or_default();
        let settings = match self.settings.get().apply(&base) {
            Ok(s) => s,
            Err(e) => {
                self.panel.set(true);
                self.error.set(e);
                return;
            }
        };
        if let Some(detail) = &saved
            && let Some(question) = model::field_change_warning(
                detail.summary.counts.total,
                &types_of(&detail.body),
                &types_of(&body),
                &|name| label_of(detail, name),
            )
            && !confirm(&question)
        {
            return;
        }
        self.saving.set(true);
        self.error.set(String::new());
        let status = self.status.get();
        let generation = self.generation.get();
        spawn_local(async move {
            let result = match &saved {
                None => {
                    api::create_form(&CreateFormBody {
                        title,
                        status,
                        body,
                        settings,
                    })
                    .await
                }
                Some(detail) => {
                    api::save_form(
                        &detail.summary.uuid,
                        &SaveFormBody {
                            rev: detail.summary.rev,
                            title: Some(title),
                            status: Some(status),
                            body: Some(body),
                            settings: Some(settings),
                        },
                    )
                    .await
                }
            };
            if !self.forms.is_alive() || self.generation.get() != generation {
                return;
            }
            self.saving.set(false);
            match result {
                Ok(detail) => {
                    // What was saved is what the sheet shows: keep the sheet and
                    // history, and take the server's form as the saved one.
                    self.body.saved.set(saved_names(&detail.body));
                    self.title.set(detail.summary.title.clone());
                    self.settings.set(SettingsForm::of(&detail.settings));
                    self.sheet.set(self.editor.get().doc().to_doc().ok());
                    self.saved.set(Some(detail));
                    self.done
                        .set("Saved. The form is live as it is now.".to_owned());
                }
                Err(SaveError::Unauthorized) => self.auth.session_expired(),
                Err(SaveError::Rejected(r)) if r.field.as_deref() == Some("rev") => {
                    self.error.set(format!(
                        "{} Someone saved this form since you opened it: copy what you \
                         changed, then open it again.",
                        r.message
                    ));
                }
                Err(SaveError::Rejected(r)) => self.error.set(r.message),
            }
        });
    }

    /// Run a list action (Copy, Trash, Restore, Delete) and read the lists again.
    fn list_write(
        self,
        done: &'static str,
        write: impl Future<Output = Result<String, SaveError>> + 'static,
    ) {
        self.error.set(String::new());
        self.done.set(String::new());
        let generation = self.generation.get();
        spawn_local(async move {
            let result = write.await;
            if !self.forms.is_alive() || self.generation.get() != generation {
                return;
            }
            match result {
                Ok(what) => {
                    self.done.set(format!("{what} {done}"));
                    self.reload();
                }
                Err(SaveError::Unauthorized) => self.auth.session_expired(),
                Err(SaveError::Rejected(r)) => self.error.set(r.message),
            }
        });
    }

    fn duplicate(self, form: FormSummary) {
        self.list_write("made.", async move {
            api::duplicate_form(&form.uuid)
                .await
                .map(|copy| format!("\u{201c}{}\u{201d}", copy.summary.title))
        });
    }

    fn move_to(self, form: FormSummary, to: FormMove) {
        let done = match to {
            FormMove::Trash => "is in the trash. Pages that show it show nothing there now.",
            FormMove::Restore => "is back, as it was.",
        };
        self.list_write(done, async move {
            api::move_form(&form.uuid, to)
                .await
                .map(|_| format!("\u{201c}{}\u{201d}", form.title))
        });
    }

    fn delete(self, form: FormSummary) {
        if !confirm(&model::delete_question(&form)) {
            return;
        }
        self.list_write("deleted for good.", async move {
            api::delete_form(&form.uuid).await.map(|n| {
                format!(
                    "\u{201c}{}\u{201d} and {} were",
                    form.title,
                    model::count(n, "submission", "submissions")
                )
            })
        });
    }

    /// The open form's submissions, in the inbox.
    fn submissions(self) {
        let Some(uuid) = self
            .saved
            .with(|s| s.as_ref().map(|d| d.summary.uuid.clone()))
        else {
            return;
        };
        if self.may_leave() {
            self.inbox.open_for(Some(uuid));
        }
    }
}

/// The field names a saved body has.
fn saved_names(body: &serde_json::Value) -> Vec<String> {
    types_of(body).into_iter().map(|(name, _)| name).collect()
}

/// Every field of a block-tree body with its control type.
fn types_of(body: &serde_json::Value) -> Vec<(String, &'static str)> {
    serde_json::from_value::<ferropress_core::block::BlockTree>(body.clone())
        .map(|tree| field_types(&tree.blocks))
        .unwrap_or_default()
}

/// A saved field's label, for the save's warning.
fn label_of(detail: &FormDetail, name: &str) -> String {
    let label = detail
        .columns
        .iter()
        .find(|c| c.name == name)
        .map(|c| c.label.clone())
        .unwrap_or_else(|| name.to_owned());
    format!("\u{201c}{label}\u{201d}")
}
