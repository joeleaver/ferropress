//! The admin API wire types + `gloo-net` fetch helpers.
//!
//! The DTOs MIRROR the JSON the admin API emits/accepts in
//! `ferropress-http/src/admin/` (the same source-of-truth-by-mirroring the islands
//! use). serde ignores unknown fields, so the client reads only what it renders.
//!
//! Every request is same-origin (`/admin/api/*`, served under the same origin as the
//! SPA at `/admin`) and carries `credentials: same-origin` so the HttpOnly
//! `fp_session` cookie rides along — the wasm can never read that cookie, the
//! browser attaches it. The guarded data endpoints return an [`ApiError`] that
//! distinguishes a 401 (expired/revoked session → re-login) from a message error;
//! where the server sends a `{ "error": … }` body (400 bad status/slug, 409 slug
//! clash) that message is surfaced verbatim so the editor can show it.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::{Request, Response};

mod menus;
mod pages;
mod posts;
mod site;
mod terms;

pub use menus::*;
pub use pages::*;
pub use posts::*;
pub use site::*;
pub use terms::*;

/// The signed-in user (safe public shape; never the password hash).
#[derive(Clone, PartialEq, Deserialize)]
pub struct UserDto {
    pub id: u64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub role: String,
}

/// `{ user }` — the login / `me` response envelope.
#[derive(Deserialize)]
struct SessionResponse {
    user: UserDto,
}

/// A post's featured image: the Media `id` (echoed back on save to set the relation)
/// and its public `url` (for the thumbnail).
#[derive(Clone, PartialEq, Deserialize)]
pub struct FeaturedMedia {
    pub id: u64,
    #[serde(default)]
    pub url: String,
}

#[derive(Serialize)]
struct LoginBody<'a> {
    username: &'a str,
    password: &'a str,
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    error: String,
}

/// Outcome of the boot `me` check / a `login`, distinguishing "not signed in" (401)
/// from a real error so the SPA can route to the login view rather than an error.
pub enum Auth {
    /// Signed in as this user.
    User(UserDto),
    /// 401 — no / invalid session (show the login view).
    Anonymous,
    /// A network or unexpected server error (message for the console/UI).
    Error(String),
}

/// `GET /admin/api/me` — who the current session belongs to. Used on boot to choose
/// the login vs list view.
pub async fn me() -> Auth {
    match Request::get("/admin/api/me")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
    {
        Ok(resp) if resp.ok() => match resp.json::<SessionResponse>().await {
            Ok(s) => Auth::User(s.user),
            Err(e) => Auth::Error(e.to_string()),
        },
        Ok(resp) if resp.status() == 401 => Auth::Anonymous,
        Ok(resp) => Auth::Error(error_message(resp).await),
        Err(e) => Auth::Error(e.to_string()),
    }
}

/// `POST /admin/api/login` — verify credentials; on success the server sets the
/// session cookie. A 401 is bad credentials (a uniform, enumeration-safe failure).
pub async fn login(username: &str, password: &str) -> Auth {
    let body = LoginBody { username, password };
    let built = Request::post("/admin/api/login")
        .credentials(RequestCredentials::SameOrigin)
        .json(&body);
    let req = match built {
        Ok(req) => req,
        Err(e) => return Auth::Error(e.to_string()),
    };
    match req.send().await {
        Ok(resp) if resp.ok() => match resp.json::<SessionResponse>().await {
            Ok(s) => Auth::User(s.user),
            Err(e) => Auth::Error(e.to_string()),
        },
        Ok(resp) if resp.status() == 401 => Auth::Anonymous,
        Ok(resp) => Auth::Error(error_message(resp).await),
        Err(e) => Auth::Error(e.to_string()),
    }
}

/// `POST /admin/api/logout` — clear the session cookie.
pub async fn logout() -> Result<(), String> {
    let resp = Request::post("/admin/api/logout")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok() {
        return Err(error_message(resp).await);
    }
    Ok(())
}

/// A failed guarded-endpoint request. Distinguishes an expired/revoked session (401)
/// so the SPA routes back to login instead of reporting a false outage — the same
/// distinction boot [`me`] makes, applied to the data endpoints too.
pub enum ApiError {
    /// 401 — the session is no longer valid; the caller should re-authenticate.
    Unauthorized,
    /// Any other failure, with a message (the server's `{ error }` body when present).
    Message(String),
}

/// SF3 remnant: a `.send()` failure means the REQUEST never reached the server
/// (DNS, connection refused, offline, CORS) — never a status the server chose,
/// which always goes through [`classify`] instead. The raw JS error
/// (`e.to_string()`, e.g. `"TypeError: Failed to fetch"`) is not something a
/// user can act on, so every send-failure site uses this fixed, human message
/// instead of surfacing it verbatim. Deliberately NOT applied to a `.json()`
/// parse failure (a malformed response body) or a request-BODY construction
/// failure (`.json(&body)`/`.body(form)`) — both indicate an actual bug, not a
/// connectivity problem, and stay as `{e}` for that signal.
const NETWORK_ERROR: &str =
    "Couldn't reach the server \u{2014} check your connection and try again.";

/// Classify a non-2xx response: a 401 is a session problem, anything else carries
/// its message.
async fn classify(resp: Response) -> ApiError {
    if resp.status() == 401 {
        ApiError::Unauthorized
    } else {
        ApiError::Message(error_message(resp).await)
    }
}

/// Minimal percent-encoding for a query-string value (the search needle): encodes the
/// characters that would break the `?q=` parameter. Enough for a title search; the
/// server trims + lowercases anyway.
fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Read a failed response's `{ error }` body, falling back to the status code.
async fn error_message(resp: Response) -> String {
    let status = resp.status();
    match resp.json::<ErrorBody>().await {
        Ok(b) if !b.error.is_empty() => b.error,
        _ => format!("request failed ({status})"),
    }
}

// ── display helpers ──────────────────────────────────────────────────────────────

/// The author-facing statuses, in ladder order: `(api value, label)`. Excludes
/// `trashed` (the API already hides trashed posts from the list).
pub const STATUSES: &[(&str, &str)] = &[
    ("draft", "Draft"),
    ("pending", "Pending"),
    ("published", "Published"),
    ("private", "Private"),
    ("scheduled", "Scheduled"),
];

/// The display label for an API status value (falls back to the raw value).
pub fn status_label(api: &str) -> String {
    STATUSES
        .iter()
        .find(|(v, _)| *v == api)
        .map(|(_, l)| (*l).to_owned())
        .unwrap_or_else(|| api.to_owned())
}

/// The inked-stamp CSS modifier for a status: published is solid green, draft is a
/// dashed ochre, everything else is steel (per the design mockup).
pub fn status_stamp_class(api: &str) -> &'static str {
    match api {
        "published" => "stamp stamp--published",
        "draft" => "stamp stamp--draft",
        _ => "stamp stamp--private",
    }
}

/// A coarse relative time from an epoch-millis instant (no date lib in the bundle):
/// "just now" / "Nm ago" / "Nh ago" / "yesterday" / "Nd ago". Empty when absent.
pub fn fmt_relative(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return String::new();
    };
    let now = js_sys::Date::now() as i64;
    let sec = (now - ms).max(0) / 1000;
    if sec < 60 {
        "just now".to_owned()
    } else if sec < 3600 {
        format!("{}m ago", sec / 60)
    } else if sec < 86_400 {
        format!("{}h ago", sec / 3600)
    } else {
        let days = sec / 86_400;
        if days == 1 {
            "yesterday".to_owned()
        } else {
            format!("{days}d ago")
        }
    }
}
