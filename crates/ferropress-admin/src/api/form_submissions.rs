//! A form's submissions: the inbox (`ManageForms`). Mirrors
//! `ferropress-http/src/admin/forms/inbox.rs`.
//!
//! Every value here was written by a visitor: the inbox shows it as text only.

use serde::{Deserialize, Serialize};

use gloo_net::http::Request;

use super::forms::Column;
use super::{ApiError, NETWORK_ERROR, SaveError, classify, encode_query, send_save};
use web_sys::RequestCredentials;

/// The server's verdict on a submission.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    #[default]
    Ok,
    Suspect,
    Spam,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Suspect => "suspect",
            Verdict::Spam => "spam",
        }
    }
}

/// What the inbox lists: every filter is optional. `from` and `to` are RFC 3339
/// instants (`to` exclusive); `q` finds a value in any field.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct SubmissionFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
}

impl SubmissionFilter {
    /// The filter as query-string pairs (`form=…&verdict=…`), each value encoded.
    pub fn query(&self) -> String {
        let mut parts = Vec::new();
        let mut add = |key: &str, value: &str| parts.push(format!("{key}={}", encode_query(value)));
        if let Some(form) = &self.form {
            add("form", form);
        }
        if let Some(verdict) = self.verdict {
            add("verdict", verdict.as_str());
        }
        if let Some(read) = self.read {
            add("read", if read { "true" } else { "false" });
        }
        if let Some(from) = &self.from {
            add("from", from);
        }
        if let Some(to) = &self.to {
            add("to", to);
        }
        if let Some(q) = &self.q {
            add("q", q);
        }
        parts.join("&")
    }
}

/// The form a submission came through.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct SubmissionForm {
    pub uuid: String,
    pub title: String,
}

/// One submission in the list.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct SubmissionRow {
    pub uuid: String,
    pub form: SubmissionForm,
    pub created_at: String,
    pub verdict: Verdict,
    #[serde(default)]
    pub signals: Vec<String>,
    pub read: bool,
    #[serde(default)]
    pub source_path: String,
    /// The values by field name, as the visitor sent them.
    #[serde(default)]
    pub values: serde_json::Map<String, serde_json::Value>,
}

/// One value under its field's label.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct LabelledValue {
    pub name: String,
    pub label: String,
    /// The field's control type (`text`, `checkbox`, …); empty for an earlier field.
    #[serde(default)]
    pub control: String,
    pub value: serde_json::Value,
}

/// One delivery of a submission to an action.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct DeliveryRow {
    pub key: String,
    pub kind: String,
    /// `pending`, `held`, `running`, `done` or `dead`.
    pub state: String,
    pub attempts: u32,
}

/// One submission, whole.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct SubmissionDetail {
    #[serde(flatten)]
    pub row: SubmissionRow,
    pub fields: Vec<LabelledValue>,
    #[serde(default)]
    pub deliveries: Vec<DeliveryRow>,
}

/// A page of the inbox.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct SubmissionPage {
    pub submissions: Vec<SubmissionRow>,
    #[serde(default)]
    pub next_cursor: Option<String>,
    /// The form's fields (current, then earlier), when the list is of one form.
    #[serde(default)]
    pub columns: Option<Vec<Column>>,
}

/// What a mark does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Read,
    Unread,
    Spam,
    NotSpam,
}

/// An export's format.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExportFormat {
    Csv,
    Json,
}

/// `GET /admin/api/form-submissions`.
pub async fn list_submissions(
    filter: &SubmissionFilter,
    cursor: Option<&str>,
) -> Result<SubmissionPage, ApiError> {
    let mut url = format!("/admin/api/form-submissions?{}", filter.query());
    if let Some(cursor) = cursor {
        url.push_str(&format!("&cursor={}", encode_query(cursor)));
    }
    let resp = Request::get(&url)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/form-submissions/{uuid}`.
pub async fn get_submission(uuid: &str) -> Result<SubmissionDetail, ApiError> {
    let resp = Request::get(&format!(
        "/admin/api/form-submissions/{}",
        encode_query(uuid)
    ))
    .credentials(RequestCredentials::SameOrigin)
    .send()
    .await
    .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

#[derive(Deserialize)]
struct Changed {
    changed: usize,
}

#[derive(Deserialize)]
struct DeletedCount {
    deleted: usize,
}

/// `POST /admin/api/form-submissions/mark`: how many changed.
pub async fn mark_submissions(uuids: &[String], mark: Mark) -> Result<usize, SaveError> {
    send_save::<_, Changed>(
        Request::post("/admin/api/form-submissions/mark"),
        &serde_json::json!({ "uuids": uuids, "mark": mark }),
    )
    .await
    .map(|c| c.changed)
}

/// What a delete removes: the named submissions, or every one a filter matches.
#[derive(Clone, PartialEq, Debug)]
pub enum DeleteTarget {
    Named(Vec<String>),
    Matching(SubmissionFilter),
}

/// `POST /admin/api/form-submissions/delete`: how many went.
pub async fn delete_submissions(target: &DeleteTarget) -> Result<usize, SaveError> {
    let body = match target {
        DeleteTarget::Named(uuids) => serde_json::json!({ "uuids": uuids }),
        DeleteTarget::Matching(filter) => serde_json::json!({ "filter": filter }),
    };
    send_save::<_, DeletedCount>(Request::post("/admin/api/form-submissions/delete"), &body)
        .await
        .map(|d| d.deleted)
}

/// The export's download address (a same-origin GET the session cookie rides on).
pub fn export_url(format: ExportFormat, filter: &SubmissionFilter) -> String {
    let format = match format {
        ExportFormat::Csv => "csv",
        ExportFormat::Json => "json",
    };
    let query = filter.query();
    if query.is_empty() {
        format!("/admin/api/form-submissions/export?format={format}")
    } else {
        format!("/admin/api/form-submissions/export?format={format}&{query}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_is_its_query_string_encoded() {
        let filter = SubmissionFilter {
            form: Some("f-1".to_owned()),
            verdict: Some(Verdict::Spam),
            read: Some(false),
            q: Some("ann@example.org".to_owned()),
            ..SubmissionFilter::default()
        };
        assert_eq!(
            filter.query(),
            "form=f-1&verdict=spam&read=false&q=ann%40example.org"
        );
        assert_eq!(
            export_url(ExportFormat::Csv, &filter),
            "/admin/api/form-submissions/export?format=csv&form=f-1&verdict=spam&read=false&q=ann%40example.org"
        );
        assert_eq!(
            export_url(ExportFormat::Json, &SubmissionFilter::default()),
            "/admin/api/form-submissions/export?format=json"
        );
    }

    #[test]
    fn a_filter_body_uses_the_servers_names() {
        let filter = SubmissionFilter {
            verdict: Some(Verdict::Suspect),
            ..SubmissionFilter::default()
        };
        assert_eq!(
            serde_json::to_value(&filter).unwrap(),
            serde_json::json!({ "verdict": "suspect" })
        );
    }

    #[test]
    fn reads_the_servers_submission() {
        let json = r#"{"uuid":"s1","form":{"uuid":"f1","title":"Contact"},
            "created_at":"2026-12-01T10:00:00Z","verdict":"ok","signals":[],"read":false,
            "definition_version":1,"source_path":"/contact/",
            "values":{"email":"ann@example.org"},
            "fields":[{"name":"email","label":"Email","control":"email","value":"ann@example.org"}],
            "deliveries":[{"key":"s1:a1","action":"a1","kind":"webhook","state":"held",
              "attempts":0,"log":[]}]}"#;
        let one: SubmissionDetail = serde_json::from_str(json).unwrap();
        assert_eq!(one.row.form.title, "Contact");
        assert_eq!(one.fields[0].label, "Email");
        assert_eq!(one.deliveries[0].state, "held");
    }
}
