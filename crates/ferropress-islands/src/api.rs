//! Island ↔ server wire types and the `gloo-net` fetch helpers.
//!
//! The DTOs mirror the JSON the island API emits/accepts in
//! `ferropress-http/src/island/` — they are the SOURCE-OF-TRUTH-by-mirroring on
//! the client side. serde ignores unknown fields, so the client deliberately
//! reads only the subset it renders; a future shared `ferropress-island-api`
//! types crate would remove the mirroring (deferred). Every fetch error collapses
//! to a `String` because the islands only ever surface a generic state to the
//! user — the real cause goes to the browser console via the panic hook / logs.

use serde::{Deserialize, Serialize};

/// A public comment as listed by `GET /api/comments` (PII fields are never sent).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CommentDto {
    pub id: u64,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_url: Option<String>,
    #[serde(default)]
    pub body: String,
    /// When it was written, as the site shows dates: formatted by the server, in the site's
    /// timezone and date format.
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub parent_id: Option<u64>,
}

/// One hit from `GET /api/search`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SearchHit {
    pub id: u64,
    /// The post's permalink, percent-encoded by the server: the result links here.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub excerpt: String,
}

/// The entry a page's comments belong to, as the comments API takes it: the `slug` or the
/// `page` parameter.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Target {
    /// The entry at this path: the page's URL path, as the browser encodes it
    /// (`caf%C3%A9`), slashes trimmed: a flat post slug like `hello`, or a nested page path
    /// like `about/team`. The API decodes it exactly as it decoded the page request, so it
    /// names the page that was served.
    #[serde(rename = "slug")]
    Path(String),
    /// The page with this id: the static front page, whose path (`/`) names nothing.
    #[serde(rename = "page")]
    Page(u64),
}

impl Target {
    /// The target of a page at `path` (its URL's) whose head names `front_page` (the content
    /// of its [`COMMENTS_PAGE_META`]). `None` at the root of a site with no static front
    /// page: a listing has no thread.
    fn of(front_page: Option<&str>, path: &str) -> Option<Self> {
        if let Some(id) = front_page.and_then(|id| id.trim().parse().ok()) {
            return Some(Target::Page(id));
        }
        let path = path.trim_matches('/');
        (!path.is_empty()).then(|| Target::Path(path.to_owned()))
    }

    /// The query parameter that names it.
    fn query(&self) -> (&'static str, String) {
        match self {
            Target::Path(path) => ("slug", path.clone()),
            Target::Page(id) => ("page", id.to_string()),
        }
    }
}

/// The `<meta>` in a static front page's head that holds the id of the page shown; mirrors
/// `ferropress_serve::comment_target::COMMENTS_PAGE_META`.
const COMMENTS_PAGE_META: &str = "fp-comments-page";

/// The `POST /api/comments` body: the target's own field (`slug` or `page`) beside the rest.
/// Omitting `author_email` when blank lets the
/// server treat it as absent (it stores email only when present).
#[derive(Serialize)]
pub struct NewComment<'a> {
    #[serde(flatten)]
    pub target: &'a Target,
    pub author_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_email: Option<&'a str>,
    pub body: &'a str,
}

/// The entry whose comments the current page shows, if it has any.
pub fn current_target() -> Option<Target> {
    let window = web_sys::window()?;
    let front_page = window
        .document()
        .and_then(|d| {
            d.query_selector(&format!("meta[name=\"{COMMENTS_PAGE_META}\"]"))
                .ok()
        })
        .flatten()
        .and_then(|meta| meta.get_attribute("content"));
    let path = window.location().pathname().unwrap_or_default();
    Target::of(front_page.as_deref(), &path)
}

/// The response header of `GET /api/comments` that says whether the entry takes new
/// comments (`true` / `false`); mirrors `ferropress_http::island::comments::COMMENTS_OPEN_HEADER`.
const COMMENTS_OPEN_HEADER: &str = "fp-comments-open";

/// A page's comment thread as `GET /api/comments` gives it.
pub struct Thread {
    /// Its approved comments.
    pub comments: Vec<CommentDto>,
    /// Whether it takes new comments. A response without the header (a server from before
    /// comments could be closed) reads as open.
    pub open: bool,
}

/// Whether a [`COMMENTS_OPEN_HEADER`] value leaves the thread open: anything but `false`.
fn open_from_header(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("false")
}

/// Why a comment wasn't posted.
#[derive(Debug, PartialEq)]
pub enum PostError {
    /// The entry's comments are closed: its author closed them after the page loaded.
    Closed,
    /// Anything else: the network, the server, or a refused input.
    Failed(String),
}

/// `GET /api/comments?slug=…` (or `?page=…`) → the approved comments of `target`, and whether
/// it takes new ones.
pub async fn fetch_comments(target: &Target) -> Result<Thread, String> {
    let (param, value) = target.query();
    let resp = gloo_net::http::Request::get("/api/comments")
        .query([(param, value.as_str())])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok() {
        return Err(format!("comments request failed: {}", resp.status()));
    }
    let open = open_from_header(resp.headers().get(COMMENTS_OPEN_HEADER).as_deref());
    let comments = resp
        .json::<Vec<CommentDto>>()
        .await
        .map_err(|e| e.to_string())?;
    Ok(Thread { comments, open })
}

/// `POST /api/comments` — submit a new (pending) comment.
pub async fn post_comment(body: &NewComment<'_>) -> Result<(), PostError> {
    let resp = gloo_net::http::Request::post("/api/comments")
        .json(body)
        .map_err(|e| PostError::Failed(e.to_string()))?
        .send()
        .await
        .map_err(|e| PostError::Failed(e.to_string()))?;
    if resp.ok() {
        return Ok(());
    }
    let status = resp.status();
    let error = resp.json::<ErrorBody>().await.ok().map(|b| b.error);
    Err(refusal(status, error.as_deref()))
}

/// An error answer's body: `{"error": "…"}`.
#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

/// What the server says when the entry's comments are closed; mirrors
/// `ferropress_http::island::comments::COMMENTS_CLOSED_MESSAGE`.
const COMMENTS_CLOSED_MESSAGE: &str = "comments are closed on this page";

/// Why a submit answered `status` (with `error` from its body) failed. Only the server's
/// own closed-comments refusal closes the thread: a 403 from something in front of the
/// site (a proxy, a firewall) is an ordinary failure the visitor can retry.
fn refusal(status: u16, error: Option<&str>) -> PostError {
    if status == 403 && error == Some(COMMENTS_CLOSED_MESSAGE) {
        PostError::Closed
    } else {
        PostError::Failed(format!("comment submit failed: {status}"))
    }
}

/// `GET /api/search?q=…` → matching published posts, best-ranked first.
pub async fn fetch_search(query: &str) -> Result<Vec<SearchHit>, String> {
    let resp = gloo_net::http::Request::get("/api/search")
        .query([("q", query)])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok() {
        return Err(format!("search request failed: {}", resp.status()));
    }
    resp.json::<Vec<SearchHit>>()
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        COMMENTS_CLOSED_MESSAGE, COMMENTS_PAGE_META, NewComment, PostError, Target,
        open_from_header, refusal,
    };

    #[test]
    fn a_page_names_its_thread_by_path_and_the_static_front_page_by_id() {
        let path = |p: &str| Some(Target::Path(p.to_owned()));
        assert_eq!(Target::of(None, "/hello/"), path("hello"));
        assert_eq!(
            Target::of(None, "/about/caf%C3%A9"),
            path("about/caf%C3%A9")
        );
        assert_eq!(Target::of(Some("42"), "/"), Some(Target::Page(42)));
        assert_eq!(Target::of(None, "/"), None, "a listing at / has no thread");
        assert_eq!(Target::of(Some("nonsense"), "/"), None);
    }

    /// The server writes the `<meta>` under the name read here. The two crates share no code, so
    /// this reads the server's source.
    #[test]
    fn the_front_page_marker_has_the_servers_name() {
        let server = include_str!("../../ferropress-serve/src/comment_target.rs");
        let written = format!("pub const COMMENTS_PAGE_META: &str = {COMMENTS_PAGE_META:?};");
        assert!(server.contains(&written), "{written}");
    }

    /// What the API reads: `slug` or `page` as a field of its own, in the query and the body.
    #[test]
    fn a_target_is_sent_as_its_own_parameter() {
        for (target, query, field) in [
            (
                Target::Path("about/team".to_owned()),
                ("slug", "about/team"),
                serde_json::json!({ "slug": "about/team" }),
            ),
            (
                Target::Page(42),
                ("page", "42"),
                serde_json::json!({ "page": 42 }),
            ),
        ] {
            let (param, value) = target.query();
            assert_eq!((param, value.as_str()), query);
            let mut expected = field;
            expected["author_name"] = "Ada".into();
            expected["body"] = "Hello.".into();
            let sent = serde_json::to_value(NewComment {
                target: &target,
                author_name: "Ada",
                author_email: None,
                body: "Hello.",
            })
            .expect("serializes");
            assert_eq!(sent, expected);
        }
    }

    #[test]
    fn only_a_false_header_closes_the_thread() {
        assert!(!open_from_header(Some("false")));
        assert!(open_from_header(Some("true")));
        assert!(
            open_from_header(None),
            "a server from before the header: open"
        );
    }

    #[test]
    fn only_the_servers_own_refusal_closes_the_thread() {
        assert_eq!(
            refusal(403, Some(COMMENTS_CLOSED_MESSAGE)),
            PostError::Closed
        );
        for (status, error) in [
            (403, None),
            (403, Some("forbidden by the firewall")),
            (500, Some(COMMENTS_CLOSED_MESSAGE)),
        ] {
            assert!(
                matches!(refusal(status, error), PostError::Failed(_)),
                "{status} {error:?}"
            );
        }
    }
}
