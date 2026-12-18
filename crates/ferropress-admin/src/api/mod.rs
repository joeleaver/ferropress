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

mod block_styles;
mod colors;
mod comments;
mod font_sizes;
mod import;
mod media;
mod menus;
mod pages;
mod posts;
mod redirects;
mod site;
mod site_files;
mod terms;
pub mod themes;
mod tokens;
mod trash;
mod users;
mod widgets;

pub use block_styles::*;
pub use colors::*;
pub use comments::*;
pub use font_sizes::*;
pub use import::*;
pub use media::*;
pub use menus::*;
pub use pages::*;
pub use posts::*;
pub use redirects::*;
pub use site::*;
pub use site_files::*;
pub use terms::*;
pub use tokens::*;
pub use trash::*;
pub use users::*;
pub use widgets::*;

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

/// `{ user, timezone }` — the login / `me` response envelope.
#[derive(Deserialize)]
pub struct Session {
    pub user: UserDto,
    /// The site time zone publish dates are shown and chosen in (`UTC` when unset).
    #[serde(default)]
    pub timezone: String,
}

/// A post's featured image: the Media `id` (echoed back on save to set the relation)
/// and its public `url` (for the thumbnail).
#[derive(Clone, PartialEq, Debug, Deserialize)]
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
    /// The request field the error is about (its JSON key, e.g. `"slug"`), when the
    /// server attributes it to one — see [`Rejection::field`].
    #[serde(default)]
    field: Option<String>,
}

/// Outcome of the boot `me` check / a `login`, distinguishing "not signed in" (401)
/// from a real error so the SPA can route to the login view rather than an error.
pub enum Auth {
    /// Signed in: the user, and the site time zone.
    User(Session),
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
        Ok(resp) if resp.ok() => match resp.json::<Session>().await {
            Ok(s) => Auth::User(s),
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
        Ok(resp) if resp.ok() => match resp.json::<Session>().await {
            Ok(s) => Auth::User(s),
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

/// A save or create the server refused, as the editor shows it: the message, and the
/// request field it names (`"slug"`, `"status"`, `"parent"`, …) so the editor can
/// mark THAT field. `field` is `None` when the server names none (or the request
/// never reached it).
#[derive(Debug, Clone, PartialEq)]
pub struct Rejection {
    pub message: String,
    pub field: Option<String>,
}

/// The outcome of a failed save or create whose refusal can name a field: the editor's
/// post/page saves and the site settings Save. Kept apart from [`ApiError`] because only
/// these calls carry a field the screen can mark.
#[derive(Debug, Clone, PartialEq)]
pub enum SaveError {
    /// 401 — the session is no longer valid; the caller should re-authenticate.
    Unauthorized,
    /// Anything else: the message, plus the field it is about when one is named.
    Rejected(Rejection),
}

impl SaveError {
    /// A failure with no field to point at (the request never reached the server,
    /// or its response couldn't be read).
    fn unattributed(message: impl Into<String>) -> Self {
        SaveError::Rejected(Rejection {
            message: message.into(),
            field: None,
        })
    }
}

/// Classify a non-2xx save/create response: a 401 is a session problem; anything
/// else is a [`Rejection`] carrying the server's message and field.
async fn classify_save(resp: Response) -> SaveError {
    let status = resp.status();
    if status == 401 {
        return SaveError::Unauthorized;
    }
    SaveError::Rejected(rejection_from(status, resp.json::<ErrorBody>().await.ok()))
}

/// Send one editor save/create (`req` with the JSON `body`) and read its success
/// body as `T`; any failure is a [`SaveError`] (see [`classify_save`]).
async fn send_save<B: Serialize, T: serde::de::DeserializeOwned>(
    req: gloo_net::http::RequestBuilder,
    body: &B,
) -> Result<T, SaveError> {
    let req = req
        .credentials(RequestCredentials::SameOrigin)
        .json(body)
        .map_err(|e| SaveError::unattributed(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| SaveError::unattributed(NETWORK_ERROR))?;
    if !resp.ok() {
        return Err(classify_save(resp).await);
    }
    resp.json::<T>()
        .await
        .map_err(|e| SaveError::unattributed(e.to_string()))
}

/// Send a write whose success has no body (204).
async fn send_empty<B: Serialize>(
    req: gloo_net::http::RequestBuilder,
    body: Option<&B>,
) -> Result<(), SaveError> {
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

/// Build the [`Rejection`] for a failed response with HTTP `status` and its parsed
/// body (`None` when it had none, or none that parsed).
fn rejection_from(status: u16, body: Option<ErrorBody>) -> Rejection {
    match body {
        Some(b) if !b.error.is_empty() => Rejection {
            message: b.error,
            field: b.field.filter(|f| !f.is_empty()),
        },
        _ => Rejection {
            message: format!("request failed ({status})"),
            field: None,
        },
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

/// A save's `publish_date` field, three-way like the server's: `None` leaves it out
/// of the body (keep the stored date), `Some(None)` sends `null` ("Publish
/// immediately": no chosen date), and `Some(Some(local))` sends that wall-clock in
/// the site's time zone (`YYYY-MM-DDTHH:MM[:SS]`).
pub type DateSend = Option<Option<String>>;

/// What a post's or page's `comments_open` reads as when the server sends none: open.
pub(crate) fn comments_open_default() -> bool {
    true
}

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

/// A coarse relative time from an epoch-millis instant (no date lib in the bundle):
/// "just now" / "Nm ago" / "Nh ago" / "yesterday" / "Nd ago". Empty when absent.
pub fn fmt_relative(ms: Option<i64>) -> String {
    fmt_relative_from(ms, js_sys::Date::now() as i64)
}

/// [`fmt_relative`] measured from `now` (epoch millis), so it can be tested off the
/// browser. An instant after `now` (a clock a little ahead) reads "just now".
pub fn fmt_relative_from(ms: Option<i64>, now: i64) -> String {
    let Some(ms) = ms else {
        return String::new();
    };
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

#[cfg(test)]
mod tests {
    use super::{ErrorBody, Rejection, fmt_relative_from, rejection_from};

    #[test]
    fn relative_times_read_coarsely() {
        let now = 10 * 86_400_000;
        assert_eq!(fmt_relative_from(None, now), "");
        assert_eq!(fmt_relative_from(Some(now - 59_000), now), "just now");
        assert_eq!(fmt_relative_from(Some(now + 5_000), now), "just now");
        assert_eq!(fmt_relative_from(Some(now - 5 * 60_000), now), "5m ago");
        assert_eq!(fmt_relative_from(Some(now - 3 * 3_600_000), now), "3h ago");
        assert_eq!(fmt_relative_from(Some(now - 86_400_000), now), "yesterday");
        assert_eq!(
            fmt_relative_from(Some(now - 12 * 86_400_000), now),
            "12d ago"
        );
    }

    fn body(json: &str) -> Option<ErrorBody> {
        Some(serde_json::from_str(json).expect("a valid error body"))
    }

    #[test]
    fn a_rejection_carries_the_field_the_server_names() {
        assert_eq!(
            rejection_from(
                409,
                body(r#"{"error":"the slug \"x\" is already in use","field":"slug"}"#)
            ),
            Rejection {
                message: r#"the slug "x" is already in use"#.to_owned(),
                field: Some("slug".to_owned()),
            }
        );
    }

    #[test]
    fn a_rejection_without_a_field_names_none() {
        assert_eq!(
            rejection_from(400, body(r#"{"error":"bad"}"#)),
            Rejection {
                message: "bad".to_owned(),
                field: None
            }
        );
        assert_eq!(
            rejection_from(400, body(r#"{"error":"bad","field":""}"#)).field,
            None
        );
    }

    #[test]
    fn an_unreadable_body_falls_back_to_the_status() {
        assert_eq!(
            rejection_from(502, None),
            Rejection {
                message: "request failed (502)".to_owned(),
                field: None
            }
        );
        assert_eq!(
            rejection_from(500, body(r#"{"error":""}"#)).message,
            "request failed (500)"
        );
    }
}
