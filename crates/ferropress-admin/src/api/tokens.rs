//! Your API tokens (any signed-in user), managed from the Profile screen. Mirrors
//! `ferropress-http/src/admin/api_tokens/`.
//!
//! A token is a bearer credential an MCP client sends as `Authorization: Bearer
//! fpat_…`; it acts as you, with your role. The list never carries a token's secret:
//! only [`create_token`]'s answer does, once.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, SaveError, classify, send_empty, send_save};

/// The field a token-name refusal names (the server's `on_field("name")`).
pub const TOKEN_NAME_FIELD: &str = "name";

/// One of your tokens (`GET /admin/api/profile/tokens` row). Never the secret.
#[derive(Clone, PartialEq, Eq, Debug, Default, Deserialize)]
pub struct ApiTokenRow {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    /// The token's first characters, to tell tokens apart: `fpat_k3J9xQ…`.
    #[serde(default)]
    pub hint: String,
    /// Epoch milliseconds.
    #[serde(default)]
    pub created_at: Option<i64>,
    /// Epoch milliseconds, to within a minute; `None` if never used.
    #[serde(default)]
    pub last_used_at: Option<i64>,
}

/// A token just made: its row, and the secret, which the server never shows again.
///
/// Deliberately not `Debug`: a stray `{:?}` must not log a live credential.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct CreatedToken {
    pub token: ApiTokenRow,
    pub secret: String,
}

#[derive(Deserialize)]
struct TokenList {
    tokens: Vec<ApiTokenRow>,
}

/// `POST /admin/api/profile/tokens` body.
#[derive(Serialize, Debug, PartialEq)]
struct NewToken<'a> {
    name: &'a str,
}

/// The `DELETE` path for token `id`.
pub fn revoke_token_path(id: u64) -> String {
    format!("/admin/api/profile/tokens/{id}")
}

/// `GET /admin/api/profile/tokens` — yours, newest first.
pub async fn list_tokens() -> Result<Vec<ApiTokenRow>, ApiError> {
    let resp = Request::get("/admin/api/profile/tokens")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<TokenList>()
        .await
        .map(|l| l.tokens)
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `POST /admin/api/profile/tokens` — make a token named `name`. The answer is the
/// only time its secret is ever shown.
pub async fn create_token(name: &str) -> Result<CreatedToken, SaveError> {
    send_save::<_, CreatedToken>(
        Request::post("/admin/api/profile/tokens"),
        &NewToken { name },
    )
    .await
}

/// `DELETE /admin/api/profile/tokens/{id}` — revoke one of yours (204).
pub async fn revoke_token(id: u64) -> Result<(), SaveError> {
    send_empty::<()>(Request::delete(&revoke_token_path(id)), None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list as the server writes it (`TokenList` / `ApiTokenDto` in
    /// `admin/api_tokens`), a never-used token's `last_used_at` as `null`.
    #[test]
    fn reads_the_servers_token_list() {
        let json = r#"{"tokens":[
            {"id":7,"name":"laptop agent","hint":"fpat_k3J9xQ…","created_at":1764800000000,"last_used_at":null},
            {"id":3,"name":"home server","hint":"fpat_Q7wnE0…","created_at":1763000000000,"last_used_at":1764790000000}]}"#;
        let list: TokenList = serde_json::from_str(json).unwrap();
        assert_eq!(list.tokens.len(), 2);
        assert_eq!(
            list.tokens[0],
            ApiTokenRow {
                id: 7,
                name: "laptop agent".to_owned(),
                hint: "fpat_k3J9xQ\u{2026}".to_owned(),
                created_at: Some(1_764_800_000_000),
                last_used_at: None,
            }
        );
        assert_eq!(list.tokens[1].last_used_at, Some(1_764_790_000_000));
    }

    /// The create answer (`CreatedToken`): the row, and the secret beside it.
    #[test]
    fn reads_the_servers_created_token() {
        let json = r#"{"token":{"id":9,"name":"ci","hint":"fpat_abc…","created_at":1,"last_used_at":null},
            "secret":"fpat_abcdefghijklmnopqrstuvwxyz0123456789"}"#;
        let created: CreatedToken = serde_json::from_str(json).unwrap();
        assert_eq!(created.token.id, 9);
        assert_eq!(created.token.name, "ci");
        assert_eq!(created.secret, "fpat_abcdefghijklmnopqrstuvwxyz0123456789");
    }

    #[test]
    fn create_sends_only_the_name_and_revoke_names_the_id() {
        assert_eq!(
            serde_json::to_value(NewToken {
                name: "laptop agent"
            })
            .unwrap(),
            serde_json::json!({ "name": "laptop agent" })
        );
        assert_eq!(revoke_token_path(42), "/admin/api/profile/tokens/42");
    }
}
