//! A refused theme request, as the screens show it. Over HTTP the status gives the kind
//! (400 invalid input, 403 forbidden, 404 not found, 409 conflict) and the body
//! `{error, field?, problems?}` the message, the request field it names and, for a
//! failed gate or an oversized theme, the problems found
//! (`docs/design/theme-editing-surface.md` section 7.1, "As built").

use serde::Deserialize;

use super::Issue;

/// What kind of refusal it is, from the status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeErrorKind {
    /// 401: the session ended; the admin routes to sign-in.
    Unauthorized,
    /// 400: the request (or the draft's content) is wrong.
    InvalidInput,
    /// 403: the caller may not manage themes.
    Forbidden,
    /// 404: no such theme, file or revision.
    NotFound,
    /// 409: the draft or the theme moved on since the caller read it.
    Conflict,
    /// The request never reached the server, or its answer could not be read.
    Network,
    /// Any other status (a 5xx).
    Server,
}

/// A refused theme request.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeError {
    pub kind: ThemeErrorKind,
    /// The HTTP status, `None` when the request never got an answer.
    pub status: Option<u16>,
    pub message: String,
    pub field: Option<String>,
    pub problems: Vec<Issue>,
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    field: Option<String>,
    #[serde(default)]
    problems: Vec<Issue>,
}

impl ThemeError {
    /// The error for a non-2xx answer with `status` and its raw `body`.
    pub fn from_response(status: u16, body: &str) -> Self {
        let kind = match status {
            401 => ThemeErrorKind::Unauthorized,
            400 | 413 | 422 => ThemeErrorKind::InvalidInput,
            403 => ThemeErrorKind::Forbidden,
            404 => ThemeErrorKind::NotFound,
            409 => ThemeErrorKind::Conflict,
            _ => ThemeErrorKind::Server,
        };
        let parsed = serde_json::from_str::<ErrorBody>(body).ok();
        let (message, field, problems) = match parsed {
            Some(b) if !b.error.trim().is_empty() => {
                (b.error, b.field.filter(|f| !f.is_empty()), b.problems)
            }
            Some(b) => (fallback_message(kind, status), None, b.problems),
            None => (fallback_message(kind, status), None, Vec::new()),
        };
        Self {
            kind,
            status: Some(status),
            message,
            field,
            problems,
        }
    }

    /// The request never reached the server (offline, DNS, refused).
    pub fn network() -> Self {
        Self {
            kind: ThemeErrorKind::Network,
            status: None,
            message: "Couldn't reach the server \u{2014} check your connection and try again."
                .to_owned(),
            field: None,
            problems: Vec::new(),
        }
    }

    /// The answer came back but could not be read: a bug, not a connectivity problem,
    /// so the reason is kept.
    pub fn unreadable(reason: impl std::fmt::Display) -> Self {
        Self {
            kind: ThemeErrorKind::Network,
            status: None,
            message: format!("The server's answer couldn't be read: {reason}"),
            field: None,
            problems: Vec::new(),
        }
    }

    pub fn is_unauthorized(&self) -> bool {
        self.kind == ThemeErrorKind::Unauthorized
    }

    /// The draft (or the theme) moved since the caller read it: reload, then retry.
    pub fn is_conflict(&self) -> bool {
        self.kind == ThemeErrorKind::Conflict
    }

    /// The gate's errors among the problems (a refused publish carries them).
    pub fn errors(&self) -> impl Iterator<Item = &Issue> {
        self.problems.iter().filter(|p| p.is_error())
    }

    /// The message with the status, for an error box: "The server answered 409: …".
    pub fn explained(&self) -> String {
        match self.status {
            Some(status) => format!("The server answered {status}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

/// The message for a refusal whose body named none.
fn fallback_message(kind: ThemeErrorKind, status: u16) -> String {
    match kind {
        ThemeErrorKind::Unauthorized => "Your session ended \u{2014} please sign in again.".to_owned(),
        ThemeErrorKind::Forbidden => "You're not allowed to manage themes.".to_owned(),
        ThemeErrorKind::NotFound => "It isn't there any more.".to_owned(),
        ThemeErrorKind::Conflict => {
            "It changed since this page loaded \u{2014} load it again.".to_owned()
        }
        _ => format!("request failed ({status})"),
    }
}
