//! The submissions inbox service: capability checks and wire shapes over
//! [`ferropress_serve::forms::submissions`], for the admin's inbox and MCP's submission
//! tools alike. Everything here needs `ManageForms`.

use serde::{Deserialize, Serialize};

use ferropress_core::role::Capability;
use ferropress_core::value::{datetime_to_rfc3339, now_millis, rfc3339_to_millis};
use ferropress_serve::forms::submissions::{
    self as inbox, Column, DeliveryRecord, ExportFormat, ExportPage, Mark,
    SUBMISSIONS_PAGE_DEFAULT, SubmissionFilter, SubmissionQuery, SubmissionRecord, Verdict,
};

use super::super::{AdminError, AuthedUser};
use super::service::titles;
use crate::AppState;

/// Which submissions, as a caller asks (every field optional; all given must hold).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    /// Only this form's (its uuid).
    #[serde(default)]
    pub form: Option<String>,
    #[serde(default)]
    pub verdict: Option<Verdict>,
    #[serde(default)]
    pub read: Option<bool>,
    /// Posted at or after this time (RFC3339).
    #[serde(default)]
    pub from: Option<String>,
    /// Posted before this time (RFC3339).
    #[serde(default)]
    pub to: Option<String>,
    /// Only those with a value containing this text, ignoring case (find by value).
    #[serde(default)]
    pub q: Option<String>,
}

impl Filter {
    /// The service's query; a malformed time is a 400 naming its field.
    pub fn query(&self) -> Result<SubmissionQuery, AdminError> {
        let time = |value: &Option<String>, field: &'static str| {
            value
                .as_deref()
                .map(|s| {
                    rfc3339_to_millis(s.trim()).ok_or_else(|| {
                        AdminError::BadRequest(format!(
                            "{s:?} is not a time: write it as RFC3339 (2026-12-15T00:00:00Z)"
                        ))
                        .on_field(field)
                    })
                })
                .transpose()
        };
        Ok(SubmissionQuery {
            filter: SubmissionFilter {
                form: self.form.clone(),
                verdict: self.verdict,
                read: self.read,
                from: time(&self.from, "from")?,
                to: time(&self.to, "to")?,
            },
            contains: self.q.clone(),
        })
    }
}

/// The form a submission was posted to.
#[derive(Debug, Clone, Serialize)]
pub struct SubmissionForm {
    pub uuid: String,
    pub title: String,
}

/// One submission as the inbox lists it. `values` are what the visitor typed.
#[derive(Debug, Clone, Serialize)]
pub struct SubmissionRow {
    pub uuid: String,
    pub form: SubmissionForm,
    /// RFC3339 UTC.
    pub created_at: String,
    pub verdict: Verdict,
    pub signals: Vec<String>,
    pub read: bool,
    pub definition_version: u32,
    pub source_path: String,
    /// Keyed by field name.
    pub values: serde_json::Map<String, serde_json::Value>,
}

/// One value of a submission, under its own definition's label.
#[derive(Debug, Clone, Serialize)]
pub struct LabelledValue {
    pub name: String,
    pub label: String,
    /// The field's control (`text`, `email`, `choice`, …).
    pub control: &'static str,
    pub value: serde_json::Value,
}

/// One submission opened: its values under the labels the visitor saw, and its
/// deliveries.
#[derive(Debug, Clone, Serialize)]
pub struct SubmissionView {
    #[serde(flatten)]
    pub row: SubmissionRow,
    pub fields: Vec<LabelledValue>,
    pub deliveries: Vec<DeliveryRecord>,
}

/// One page of the inbox.
#[derive(Debug, Clone, Serialize)]
pub struct SubmissionList {
    pub submissions: Vec<SubmissionRow>,
    /// What to pass as `cursor` for the next page; absent on the last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// With a form named: its columns (current fields, then earlier ones).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<Column>>,
}

fn row_of(record: SubmissionRecord, title: String) -> SubmissionRow {
    SubmissionRow {
        form: SubmissionForm {
            uuid: record.form_uuid,
            title,
        },
        uuid: record.uuid,
        created_at: datetime_to_rfc3339(record.created_at).unwrap_or_default(),
        verdict: record.verdict,
        signals: record.signals,
        read: record.read,
        definition_version: record.definition_version,
        source_path: record.source_path,
        values: record.values,
    }
}

/// One page of the submissions `filter` matches, newest first.
pub async fn list(
    state: &AppState,
    who: &AuthedUser,
    filter: &Filter,
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Result<SubmissionList, AdminError> {
    who.require(Capability::ManageForms)?;
    let query = filter.query()?;
    let page = inbox::list_submissions(
        state.store.as_ref(),
        &query,
        cursor,
        limit.unwrap_or(SUBMISSIONS_PAGE_DEFAULT),
    )
    .await?;
    let titles = titles(state).await?;
    let columns = match &filter.form {
        Some(form) => Some(inbox::form_columns(state.store.as_ref(), form).await?),
        None => None,
    };
    Ok(SubmissionList {
        submissions: page
            .items
            .into_iter()
            .map(|r| {
                let title = titles.get(&r.form_uuid).cloned().unwrap_or_default();
                row_of(r, title)
            })
            .collect(),
        next_cursor: page.next_cursor,
        columns,
    })
}

/// Submission `uuid`, opened.
pub async fn get(
    state: &AppState,
    who: &AuthedUser,
    uuid: &str,
) -> Result<SubmissionView, AdminError> {
    who.require(Capability::ManageForms)?;
    let detail = inbox::get_submission(state.store.as_ref(), uuid).await?;
    let title = titles(state)
        .await?
        .remove(&detail.record.form_uuid)
        .unwrap_or_default();
    let fields = detail
        .definition
        .fields
        .iter()
        .map(|f| LabelledValue {
            name: f.name.clone(),
            label: f.label.clone(),
            control: f.control.type_name(),
            value: detail
                .record
                .values
                .get(&f.name)
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        })
        .collect();
    Ok(SubmissionView {
        row: row_of(detail.record, title),
        fields,
        deliveries: detail.deliveries,
    })
}

/// Mark the submissions `uuids` name; answers how many changed.
pub async fn mark(
    state: &AppState,
    who: &AuthedUser,
    uuids: &[String],
    mark: Mark,
) -> Result<usize, AdminError> {
    who.require(Capability::ManageForms)?;
    Ok(inbox::mark_submissions(state.store.as_ref(), uuids, mark, now_millis()).await?)
}

/// What to delete: the submissions named, or every one a filter matches.
#[derive(Debug, Clone)]
pub enum DeleteTarget {
    Named(Vec<String>),
    Matching(Filter),
}

/// Delete submissions for good, with their deliveries; answers how many.
pub async fn delete(
    state: &AppState,
    who: &AuthedUser,
    target: DeleteTarget,
) -> Result<usize, AdminError> {
    who.require(Capability::ManageForms)?;
    let store = state.store.as_ref();
    Ok(match target {
        DeleteTarget::Named(uuids) => inbox::delete_submissions(store, &uuids).await?,
        DeleteTarget::Matching(filter) => inbox::delete_matching(store, &filter.query()?).await?,
    })
}

/// Export the submissions `filter` matches: a page of `limit` after `cursor`, or all
/// of them when `limit` is `None`.
pub async fn export(
    state: &AppState,
    who: &AuthedUser,
    filter: &Filter,
    format: ExportFormat,
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Result<ExportPage, AdminError> {
    who.require(Capability::ManageForms)?;
    let query = filter.query()?;
    Ok(inbox::export_submissions(state.store.as_ref(), &query, format, cursor, limit).await?)
}
