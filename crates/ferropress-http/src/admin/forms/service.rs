//! The Forms service: the capability checks and wire shapes behind the admin Forms API,
//! callable by any admin surface (the HTTP handlers in [`super`], and MCP's form tools)
//! with the caller's [`AuthedUser`]. Every rule of a form is
//! [`ferropress_serve::forms`]'s; this layer reads the request into its input and its
//! records into the rows the API answers.

use std::collections::BTreeMap;

use serde::Serialize;

use ferropress_core::BlockTree;
use ferropress_core::forms::{FormSettings, FormStatus};
use ferropress_core::media_usage::HolderKind;
use ferropress_core::role::Capability;
use ferropress_core::value::{TypeName, datetime_to_rfc3339, now_millis};
use ferropress_serve::forms::submissions::{
    Column, SubmissionCounts, form_columns, submission_counts,
};
use ferropress_serve::forms::{self, FormInput, FormRecord};

use super::super::{AdminError, AuthedUser};
use crate::AppState;
use crate::fields::str_field;

/// A form as written: the whole of what an author sets.
#[derive(Debug, Clone)]
pub struct FormArgs {
    pub title: String,
    pub status: FormStatus,
    /// The body, as block-tree JSON.
    pub body: serde_json::Value,
    /// The settings JSON; `None`: every default.
    pub settings: Option<serde_json::Value>,
}

/// A change to a form: each `None` keeps what is stored.
#[derive(Debug, Clone, Default)]
pub struct FormPatch {
    pub title: Option<String>,
    pub status: Option<FormStatus>,
    pub body: Option<serde_json::Value>,
    pub settings: Option<serde_json::Value>,
}

/// A post, page or widget that shows a form.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FormPlace {
    /// `post`, `page` or `widget`.
    pub kind: &'static str,
    pub id: u64,
    /// Its title (a post or page's slug when it has none).
    pub label: String,
}

/// A form as the Forms list shows it.
#[derive(Debug, Clone, Serialize)]
pub struct FormSummary {
    pub uuid: String,
    pub title: String,
    /// `open` or `closed`.
    pub status: FormStatus,
    /// What a save must send back to overwrite it.
    pub rev: u64,
    pub definition_version: u32,
    /// RFC3339 UTC.
    pub created_at: String,
    pub updated_at: String,
    /// When it went to the trash; absent when it isn't there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trashed_at: Option<String>,
    pub action_count: usize,
    pub counts: SubmissionCounts,
    /// Where it shows.
    pub embedded_in: Vec<FormPlace>,
}

/// A form with everything its editor needs.
#[derive(Debug, Clone, Serialize)]
pub struct FormDetail {
    #[serde(flatten)]
    pub summary: FormSummary,
    /// Its body, as block-tree JSON.
    pub body: serde_json::Value,
    pub settings: FormSettings,
    /// Its actions, as the actions service wrote them (read-only here).
    pub actions: serde_json::Value,
    /// Its inbox's columns: current fields, then earlier ones.
    pub columns: Vec<Column>,
}

/// A form an author may embed: any author can embed a form, so this is all they see.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EmbeddableForm {
    pub uuid: String,
    pub title: String,
    pub status: FormStatus,
    /// In the trash: an embed of it renders nothing.
    pub trashed: bool,
}

fn rfc3339(millis: i64) -> String {
    datetime_to_rfc3339(millis).unwrap_or_default()
}

/// Read `body` and `settings` JSON into the service's input.
fn input_of(
    title: String,
    status: FormStatus,
    body: serde_json::Value,
    settings: FormSettings,
) -> Result<FormInput, AdminError> {
    let body = BlockTree::from_json_value(body).map_err(|e| {
        AdminError::BadRequest(format!("the body is not a valid block tree: {e}")).on_field("body")
    })?;
    Ok(FormInput {
        title,
        status,
        body,
        settings,
    })
}

fn settings_of(value: serde_json::Value) -> Result<FormSettings, AdminError> {
    FormSettings::from_json(value)
        .map_err(|e| AdminError::BadRequest(format!("form settings: {e}")).on_field("settings"))
}

/// The places `form` shows, labelled.
async fn places(state: &AppState, uuid: &str) -> Result<Vec<FormPlace>, AdminError> {
    let holders = forms::embedded_in(state.store.as_ref(), uuid).await?;
    let mut out = Vec::new();
    for (kind, ids) in holders {
        let name = match kind {
            HolderKind::Post => "post",
            HolderKind::Page => "page",
            HolderKind::Widget => "widget",
            // Only posts, pages and widgets embed forms.
            HolderKind::Setting | HolderKind::Form => continue,
        };
        let rows = state
            .store
            .get_many(&TypeName::from(kind.type_name()), &ids)
            .await?;
        for row in rows {
            let label = match (str_field(&row, "title"), str_field(&row, "slug")) {
                (Some(t), _) if !t.trim().is_empty() => t,
                (_, Some(slug)) if !slug.is_empty() => slug,
                _ => format!("{name} #{}", row.id.0),
            };
            out.push(FormPlace {
                kind: name,
                id: row.id.0,
                label,
            });
        }
    }
    Ok(out)
}

async fn summary(state: &AppState, form: &FormRecord) -> Result<FormSummary, AdminError> {
    Ok(FormSummary {
        uuid: form.uuid.clone(),
        title: form.title.clone(),
        status: form.status,
        rev: form.rev,
        definition_version: form.definition_version,
        created_at: rfc3339(form.created_at),
        updated_at: rfc3339(form.updated_at),
        trashed_at: form.trashed_at.map(rfc3339),
        action_count: form.action_count(),
        counts: submission_counts(state.store.as_ref(), &form.uuid).await?,
        embedded_in: places(state, &form.uuid).await?,
    })
}

async fn detail(state: &AppState, form: FormRecord) -> Result<FormDetail, AdminError> {
    Ok(FormDetail {
        summary: summary(state, &form).await?,
        body: form.body.to_json_value()?,
        settings: form.settings.clone(),
        actions: form.actions.clone(),
        columns: form_columns(state.store.as_ref(), &form.uuid).await?,
    })
}

/// Every form out of the trash (`trashed` false) or in it, newest first. `ManageForms`.
pub async fn list(
    state: &AppState,
    who: &AuthedUser,
    trashed: bool,
) -> Result<Vec<FormSummary>, AdminError> {
    who.require(Capability::ManageForms)?;
    let mut out = Vec::new();
    for form in forms::list_forms(state.store.as_ref(), trashed).await? {
        out.push(summary(state, &form).await?);
    }
    Ok(out)
}

/// Every form, as an author picking one to embed sees it. Anyone who may write content.
pub async fn embeddable(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<EmbeddableForm>, AdminError> {
    who.require(Capability::EditOwnContent)?;
    let mut out = Vec::new();
    for trashed in [false, true] {
        for form in forms::list_forms(state.store.as_ref(), trashed).await? {
            out.push(EmbeddableForm {
                uuid: form.uuid,
                title: form.title,
                status: form.status,
                trashed,
            });
        }
    }
    Ok(out)
}

/// Form `uuid`, with its body, settings, actions and columns. `ManageForms`.
pub async fn get(state: &AppState, who: &AuthedUser, uuid: &str) -> Result<FormDetail, AdminError> {
    who.require(Capability::ManageForms)?;
    let form = forms::get_form(state.store.as_ref(), uuid).await?;
    detail(state, form).await
}

/// Create a form. `ManageForms`.
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    args: FormArgs,
) -> Result<FormDetail, AdminError> {
    who.require(Capability::ManageForms)?;
    let settings = match args.settings {
        Some(value) => settings_of(value)?,
        None => FormSettings::default(),
    };
    let input = input_of(args.title, args.status, args.body, settings)?;
    let form = forms::create_form(state.store.as_ref(), input, now_millis()).await?;
    detail(state, form).await
}

/// Change form `uuid`, which the caller read at `rev`: what `patch` gives replaces what
/// is stored, the rest is kept. Never touches its actions. `ManageForms`.
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    uuid: &str,
    rev: u64,
    patch: FormPatch,
) -> Result<FormDetail, AdminError> {
    who.require(Capability::ManageForms)?;
    if patch.title.is_none()
        && patch.status.is_none()
        && patch.body.is_none()
        && patch.settings.is_none()
    {
        return Err(AdminError::BadRequest(
            "give at least one of title, status, body or settings".to_owned(),
        ));
    }
    let current = forms::get_form(state.store.as_ref(), uuid).await?;
    let settings = match patch.settings {
        Some(value) => settings_of(value)?,
        None => current.settings,
    };
    let body = match patch.body {
        Some(body) => body,
        None => current.body.to_json_value()?,
    };
    let input = input_of(
        patch.title.unwrap_or(current.title),
        patch.status.unwrap_or(current.status),
        body,
        settings,
    )?;
    let form = forms::save_form(state.store.as_ref(), uuid, rev, input, now_millis()).await?;
    detail(state, form).await
}

/// Copy form `uuid` as a new form, without its actions or submissions. `ManageForms`.
pub async fn duplicate(
    state: &AppState,
    who: &AuthedUser,
    uuid: &str,
    title: Option<String>,
) -> Result<FormDetail, AdminError> {
    who.require(Capability::ManageForms)?;
    let form = forms::duplicate_form(state.store.as_ref(), uuid, title, now_millis()).await?;
    detail(state, form).await
}

/// Put form `uuid` in the trash. `ManageForms`.
pub async fn trash(
    state: &AppState,
    who: &AuthedUser,
    uuid: &str,
) -> Result<FormSummary, AdminError> {
    who.require(Capability::ManageForms)?;
    let form = forms::trash_form(state.store.as_ref(), uuid, now_millis()).await?;
    summary(state, &form).await
}

/// Bring form `uuid` back from the trash. `ManageForms`.
pub async fn restore(
    state: &AppState,
    who: &AuthedUser,
    uuid: &str,
) -> Result<FormSummary, AdminError> {
    who.require(Capability::ManageForms)?;
    let form = forms::restore_form(state.store.as_ref(), uuid, now_millis()).await?;
    summary(state, &form).await
}

/// Delete form `uuid` for good, with its submissions: only from the trash, never while
/// embedded. Answers how many submissions went with it. `ManageForms`.
pub async fn delete_permanently(
    state: &AppState,
    who: &AuthedUser,
    uuid: &str,
) -> Result<usize, AdminError> {
    who.require(Capability::ManageForms)?;
    let submissions = forms::submission_count(state.store.as_ref(), uuid).await?;
    forms::delete_form(state.store.as_ref(), uuid).await?;
    Ok(submissions)
}

/// The forms by uuid, for labelling submissions with their form's title.
pub(super) async fn titles(state: &AppState) -> Result<BTreeMap<String, String>, AdminError> {
    let mut out = BTreeMap::new();
    for trashed in [false, true] {
        for form in forms::list_forms(state.store.as_ref(), trashed).await? {
            out.insert(form.uuid, form.title);
        }
    }
    Ok(out)
}
