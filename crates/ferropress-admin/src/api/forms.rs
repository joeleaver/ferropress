//! Forms and their submissions (`ManageForms`, Editor and up; the embeddable list
//! for any author). Mirrors `ferropress-http/src/admin/forms/`.
//!
//! Visitors write the submissions' values: the screens show them as text, never as
//! markup.

use ferropress_core::forms::{FormSettings, FormStatus};
use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, SaveError, classify, encode_query, send_save};

/// Where a form shows (`FormUsage`): a post, a page or a widget.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct FormPlace {
    /// `post`, `page` or `widget`.
    pub kind: String,
    pub id: u64,
    /// Its title, or the widget's area.
    #[serde(default)]
    pub label: String,
}

/// A form's submission counts.
#[derive(Clone, Copy, PartialEq, Debug, Default, Deserialize)]
pub struct SubmissionCounts {
    pub total: usize,
    pub unread: usize,
    pub suspect: usize,
    pub spam: usize,
}

/// One form in the lists.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct FormSummary {
    pub uuid: String,
    pub title: String,
    pub status: FormStatus,
    pub rev: u64,
    pub definition_version: u32,
    pub updated_at: String,
    #[serde(default)]
    pub trashed_at: Option<String>,
    #[serde(default)]
    pub counts: SubmissionCounts,
    #[serde(default)]
    pub embedded_in: Vec<FormPlace>,
}

/// A stored field, for the inbox's columns: its name, its label, and whether only
/// an older version of the form had it.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Column {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub earlier: bool,
}

/// One form, whole: what the form editor opens.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct FormDetail {
    #[serde(flatten)]
    pub summary: FormSummary,
    /// Its body as block-tree JSON.
    pub body: serde_json::Value,
    pub settings: FormSettings,
    #[serde(default)]
    pub columns: Vec<Column>,
}

/// A form an author may embed.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct EmbeddableForm {
    pub uuid: String,
    pub title: String,
    pub status: FormStatus,
    #[serde(default)]
    pub trashed: bool,
}

#[derive(Deserialize)]
struct FormList {
    forms: Vec<FormSummary>,
}

#[derive(Deserialize)]
struct EmbeddableList {
    forms: Vec<EmbeddableForm>,
}

/// `POST /admin/api/forms`.
#[derive(Serialize, Debug, PartialEq)]
pub struct CreateFormBody {
    pub title: String,
    pub status: FormStatus,
    pub body: serde_json::Value,
    pub settings: FormSettings,
}

/// `PUT /admin/api/forms/{uuid}`: what changed, against `rev`.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct SaveFormBody {
    pub rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<FormStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<FormSettings>,
}

async fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, ApiError> {
    let resp = Request::get(url)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<T>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/forms` (or the trash).
pub async fn list_forms(trash: bool) -> Result<Vec<FormSummary>, ApiError> {
    let url = if trash {
        "/admin/api/forms/trash"
    } else {
        "/admin/api/forms"
    };
    get_json::<FormList>(url).await.map(|l| l.forms)
}

/// `GET /admin/api/forms/embeddable`.
pub async fn embeddable_forms() -> Result<Vec<EmbeddableForm>, ApiError> {
    get_json::<EmbeddableList>("/admin/api/forms/embeddable")
        .await
        .map(|l| l.forms)
}

/// `GET /admin/api/forms/{uuid}`.
pub async fn get_form(uuid: &str) -> Result<FormDetail, ApiError> {
    get_json(&format!("/admin/api/forms/{}", encode_query(uuid))).await
}

/// `POST /admin/api/forms`.
pub async fn create_form(body: &CreateFormBody) -> Result<FormDetail, SaveError> {
    send_save(Request::post("/admin/api/forms"), body).await
}

/// `PUT /admin/api/forms/{uuid}`.
pub async fn save_form(uuid: &str, body: &SaveFormBody) -> Result<FormDetail, SaveError> {
    send_save(
        Request::put(&format!("/admin/api/forms/{}", encode_query(uuid))),
        body,
    )
    .await
}

/// The form lifecycle's one-word writes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FormMove {
    Trash,
    Restore,
}

/// `POST /admin/api/forms/{uuid}/trash|restore`.
pub async fn move_form(uuid: &str, to: FormMove) -> Result<FormSummary, SaveError> {
    let verb = match to {
        FormMove::Trash => "trash",
        FormMove::Restore => "restore",
    };
    send_save(
        Request::post(&format!("/admin/api/forms/{}/{verb}", encode_query(uuid))),
        &serde_json::json!({}),
    )
    .await
}

/// `POST /admin/api/forms/{uuid}/duplicate`.
pub async fn duplicate_form(uuid: &str) -> Result<FormDetail, SaveError> {
    send_save(
        Request::post(&format!(
            "/admin/api/forms/{}/duplicate",
            encode_query(uuid)
        )),
        &serde_json::json!({}),
    )
    .await
}

#[derive(Deserialize)]
struct Deleted {
    submissions_deleted: usize,
}

/// `DELETE /admin/api/forms/{uuid}`: how many submissions went with it.
pub async fn delete_form(uuid: &str) -> Result<usize, SaveError> {
    let req = Request::delete(&format!("/admin/api/forms/{}", encode_query(uuid)))
        .credentials(RequestCredentials::SameOrigin)
        .build()
        .map_err(|e| SaveError::unattributed(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| SaveError::unattributed(NETWORK_ERROR))?;
    if !resp.ok() {
        return Err(super::classify_save(resp).await);
    }
    resp.json::<Deleted>()
        .await
        .map(|d| d.submissions_deleted)
        .map_err(|e| SaveError::unattributed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A form as the server writes it (`FormDetail` in `admin/forms/service.rs`).
    #[test]
    fn reads_the_servers_form() {
        let json = r#"{"uuid":"u1","title":"Contact","status":"open","rev":3,
            "definition_version":2,"created_at":"2026-12-01T10:00:00Z",
            "updated_at":"2026-12-02T10:00:00Z","action_count":0,
            "counts":{"total":4,"unread":1,"suspect":0,"spam":2},
            "embedded_in":[{"kind":"page","id":7,"label":"Contact us"}],
            "body":{"schema_version":1,"blocks":[]},
            "settings":{"success_message":"Thanks","closed_message":"Closed",
              "retention":{"days":30},"antispam":{"min_seconds":3}},
            "actions":[],"columns":[{"name":"email","label":"Email","earlier":false}]}"#;
        let form: FormDetail = serde_json::from_str(json).unwrap();
        assert_eq!(form.summary.rev, 3);
        assert_eq!(form.summary.counts.unread, 1);
        assert_eq!(form.summary.embedded_in[0].label, "Contact us");
        assert_eq!(form.settings.success_message, "Thanks");
        assert_eq!(form.columns[0].name, "email");
    }

    /// A save sends only what changed, under the server's names.
    #[test]
    fn a_save_sends_only_what_changed() {
        let body = SaveFormBody {
            rev: 2,
            status: Some(FormStatus::Closed),
            ..SaveFormBody::default()
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({"rev": 2, "status": "closed"})
        );
    }
}
