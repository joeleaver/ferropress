//! Users (Administrator-only) and your own profile. Mirrors
//! `ferropress-http/src/admin/users/` and `profile.rs`.
//!
//! Every write returns a [`SaveError`], so a refusal names the field it is
//! about (`username`, `email`, `role`, `password`, `reassign_to`,
//! `current_password`, …) and the form can mark it.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::{Request, RequestBuilder};

use super::{
    ApiError, NETWORK_ERROR, SaveError, SessionResponse, UserDto, classify, classify_save,
    send_save,
};

/// The roles, highest first, as `(api value, label)`.
pub const ROLES: &[(&str, &str)] = &[
    ("administrator", "Administrator"),
    ("editor", "Editor"),
    ("author", "Author"),
    ("contributor", "Contributor"),
    ("subscriber", "Subscriber"),
];

/// A role's label (`"author"` → `"Author"`); an unknown value shows as sent.
pub fn role_label(role: &str) -> String {
    ROLES
        .iter()
        .find(|(value, _)| *value == role)
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_else(|| role.to_owned())
}

/// One account on the Users screen (`GET /admin/api/users` row).
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
pub struct UserRow {
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub role: String,
    /// Posts they author (trash included).
    #[serde(default)]
    pub posts: usize,
    /// Pages they author (trash included).
    #[serde(default)]
    pub pages: usize,
}

impl UserRow {
    /// Whether deleting them needs someone to give their content to.
    pub fn authors_content(&self) -> bool {
        self.posts + self.pages > 0
    }
}

#[derive(Deserialize)]
struct UserList {
    users: Vec<UserRow>,
}

#[derive(Deserialize)]
struct UserResponse {
    user: UserRow,
}

/// `POST /admin/api/users` body.
#[derive(Serialize, Debug, PartialEq)]
pub struct NewUser {
    pub username: String,
    /// Left out when blank: the server uses the username.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub email: String,
    pub role: String,
    pub password: String,
}

/// `PUT /admin/api/users/{id}` body: only the fields being changed.
#[derive(Serialize, Debug, PartialEq, Default)]
pub struct UserChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

impl UserChanges {
    pub fn is_empty(&self) -> bool {
        *self == UserChanges::default()
    }
}

/// `GET /admin/api/users`.
pub async fn list_users() -> Result<Vec<UserRow>, ApiError> {
    let resp = Request::get("/admin/api/users")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<UserList>()
        .await
        .map(|l| l.users)
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `POST /admin/api/users`.
pub async fn create_user(user: &NewUser) -> Result<UserRow, SaveError> {
    send_save::<_, UserResponse>(Request::post("/admin/api/users"), user)
        .await
        .map(|r| r.user)
}

/// `PUT /admin/api/users/{id}`.
pub async fn update_user(id: u64, changes: &UserChanges) -> Result<UserRow, SaveError> {
    send_save::<_, UserResponse>(Request::put(&format!("/admin/api/users/{id}")), changes)
        .await
        .map(|r| r.user)
}

#[derive(Serialize)]
struct PasswordBody<'a> {
    password: &'a str,
}

/// `PUT /admin/api/users/{id}/password` — signs that user out everywhere.
pub async fn set_user_password(id: u64, password: &str) -> Result<(), SaveError> {
    let req = Request::put(&format!("/admin/api/users/{id}/password"));
    send_empty(req, Some(&PasswordBody { password })).await
}

/// The `DELETE` path for user `id`, giving their content to `reassign_to`.
pub fn delete_user_path(id: u64, reassign_to: Option<u64>) -> String {
    match reassign_to {
        Some(heir) => format!("/admin/api/users/{id}?reassign_to={heir}"),
        None => format!("/admin/api/users/{id}"),
    }
}

/// `DELETE /admin/api/users/{id}[?reassign_to=N]`.
pub async fn delete_user(id: u64, reassign_to: Option<u64>) -> Result<(), SaveError> {
    send_empty::<()>(Request::delete(&delete_user_path(id, reassign_to)), None).await
}

#[derive(Serialize)]
struct ProfileBody<'a> {
    display_name: &'a str,
}

/// `PUT /admin/api/profile` — your display name; returns your session user.
pub async fn update_profile(display_name: &str) -> Result<UserDto, SaveError> {
    send_save::<_, SessionResponse>(
        Request::put("/admin/api/profile"),
        &ProfileBody { display_name },
    )
    .await
    .map(|s| s.user)
}

#[derive(Serialize)]
struct ChangePasswordBody<'a> {
    current_password: &'a str,
    new_password: &'a str,
}

/// `PUT /admin/api/profile/password` — your password. The response sets a fresh
/// session cookie for this browser; your other sessions end.
pub async fn change_password(current_password: &str, new_password: &str) -> Result<(), SaveError> {
    let body = ChangePasswordBody {
        current_password,
        new_password,
    };
    send_empty(Request::put("/admin/api/profile/password"), Some(&body)).await
}

/// Send a write whose success has no body (204).
async fn send_empty<B: Serialize>(req: RequestBuilder, body: Option<&B>) -> Result<(), SaveError> {
    let req = req.credentials(RequestCredentials::SameOrigin);
    let req = match body {
        Some(body) => req.json(body),
        None => req.build(),
    }
    .map_err(|e| SaveError::unattributed(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| SaveError::unattributed(NETWORK_ERROR))?;
    if !resp.ok() {
        return Err(classify_save(resp).await);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list row as the server writes it (`UserRow` in `admin/users`).
    #[test]
    fn reads_the_servers_user_list() {
        let json = r#"{"users":[{"id":3,"username":"ann","display_name":"Ann",
            "email":"ann@example.test","role":"author","posts":2,"pages":0},
            {"id":1,"username":"jane","display_name":"Jane","email":"j@x.test",
             "role":"administrator","posts":0,"pages":0}]}"#;
        let list: UserList = serde_json::from_str(json).unwrap();
        assert_eq!(list.users.len(), 2);
        assert_eq!(list.users[0].username, "ann");
        assert!(list.users[0].authors_content());
        assert!(!list.users[1].authors_content());
    }

    /// Only the changed fields go on the wire, under the server's names.
    #[test]
    fn changes_send_only_what_changed() {
        let changes = UserChanges {
            role: Some("editor".to_owned()),
            ..UserChanges::default()
        };
        assert_eq!(
            serde_json::to_value(&changes).unwrap(),
            serde_json::json!({ "role": "editor" })
        );
        assert!(UserChanges::default().is_empty());
        let new = NewUser {
            username: "bo".to_owned(),
            display_name: None,
            email: "bo@x.test".to_owned(),
            role: "author".to_owned(),
            password: "pw-pw-pw-pw".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&new).unwrap(),
            serde_json::json!({
                "username": "bo", "email": "bo@x.test", "role": "author", "password": "pw-pw-pw-pw"
            })
        );
        let body = ChangePasswordBody {
            current_password: "a",
            new_password: "b",
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({ "current_password": "a", "new_password": "b" })
        );
    }

    #[test]
    fn delete_names_the_heir_in_the_query() {
        assert_eq!(delete_user_path(4, None), "/admin/api/users/4");
        assert_eq!(
            delete_user_path(4, Some(9)),
            "/admin/api/users/4?reassign_to=9"
        );
    }

    #[test]
    fn role_labels_cover_every_role() {
        assert_eq!(role_label("contributor"), "Contributor");
        assert_eq!(role_label("odd"), "odd");
    }
}
