//! Redirects (Administrator-only). Mirrors `ferropress-http/src/admin/redirects/`.
//!
//! Every write returns a [`SaveError`], so a refusal names the field it is about
//! (`from_path`, `to_path`, `status_code`) and the form can mark it.

use ferropress_core::redirects::RedirectOrigin;
use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, SaveError, classify, send_empty, send_save};

/// One redirect (`GET /admin/api/redirects` row), as stored: `from_path` decoded and
/// normalized, `to_path` a local path or an absolute `http(s)` URL.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
pub struct RedirectRow {
    pub id: u64,
    #[serde(default)]
    pub from_path: String,
    #[serde(default)]
    pub to_path: String,
    #[serde(default)]
    pub status_code: u32,
    /// An administrator's redirect (content can't take its path) or one recorded when
    /// content moved. A server that doesn't send it means automatic.
    #[serde(default)]
    pub origin: RedirectOrigin,
}

#[derive(Deserialize)]
struct RedirectList {
    redirects: Vec<RedirectRow>,
}

#[derive(Deserialize)]
struct RedirectResponse {
    redirect: RedirectRow,
}

/// The `POST`/`PUT` body: the whole redirect, as typed (the server canonicalizes it).
#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct RedirectBody {
    pub from_path: String,
    pub to_path: String,
    pub status_code: u32,
}

/// `GET /admin/api/redirects`.
pub async fn list_redirects() -> Result<Vec<RedirectRow>, ApiError> {
    let resp = Request::get("/admin/api/redirects")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<RedirectList>()
        .await
        .map(|l| l.redirects)
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `POST /admin/api/redirects`.
pub async fn create_redirect(body: &RedirectBody) -> Result<RedirectRow, SaveError> {
    send_save::<_, RedirectResponse>(Request::post("/admin/api/redirects"), body)
        .await
        .map(|r| r.redirect)
}

/// `PUT /admin/api/redirects/{id}`.
pub async fn update_redirect(id: u64, body: &RedirectBody) -> Result<RedirectRow, SaveError> {
    send_save::<_, RedirectResponse>(Request::put(&format!("/admin/api/redirects/{id}")), body)
        .await
        .map(|r| r.redirect)
}

/// `DELETE /admin/api/redirects/{id}`.
pub async fn delete_redirect(id: u64) -> Result<(), SaveError> {
    send_empty::<()>(Request::delete(&format!("/admin/api/redirects/{id}")), None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list and the single-row answer as the server writes them (`RedirectList`,
    /// `RedirectResponse` in `admin/redirects`).
    #[test]
    fn reads_the_servers_redirects() {
        let json = r#"{"redirects":[{"id":7,"from_path":"/wp/sms-opt-in",
            "to_path":"/sms-opt-in","status_code":301,"origin":"manual"},
            {"id":9,"from_path":"/sale","to_path":"https://shop.example.com/",
             "status_code":307,"origin":"auto"}]}"#;
        let list: RedirectList = serde_json::from_str(json).unwrap();
        assert_eq!(list.redirects.len(), 2);
        assert_eq!(list.redirects[0].from_path, "/wp/sms-opt-in");
        assert_eq!(list.redirects[1].status_code, 307);
        assert_eq!(list.redirects[0].origin, RedirectOrigin::Manual);
        assert_eq!(list.redirects[1].origin, RedirectOrigin::Auto);
        let one: RedirectResponse = serde_json::from_str(
            r#"{"redirect":{"id":1,"from_path":"/a","to_path":"/b","status_code":308}}"#,
        )
        .unwrap();
        assert_eq!(one.redirect.id, 1);
        assert_eq!(
            one.redirect.origin,
            RedirectOrigin::Auto,
            "absent: automatic"
        );
    }

    /// The body goes on the wire under the server's field names.
    #[test]
    fn body_uses_the_servers_names() {
        let body = RedirectBody {
            from_path: "/old".to_owned(),
            to_path: "/new".to_owned(),
            status_code: 302,
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({ "from_path": "/old", "to_path": "/new", "status_code": 302 })
        );
    }
}
