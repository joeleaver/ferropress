//! Reading stored comments for the moderation screen: each comment's status and
//! remembered prior status, the per-status counts, and the wire row with the post or page
//! it was left on.

use serde::Serialize;

use ferropress_core::value::{Object, ObjectId, TypeName, Value, datetime_to_rfc3339};
use ferropress_core::{COMMENT_TYPE, CommentStatus, PAGE_TYPE, POST_TYPE, Status};

use crate::AppState;
use crate::admin::AdminError;
use crate::fields::{datetime_field, str_field};

/// The `Comment.meta` key holding the status a comment had before it went to spam or the
/// trash, which a restore returns it to.
pub(super) const PRIOR_KEY: &str = "moderation_prior";

/// Parse a stored status string.
pub(super) fn parse_status(s: &str) -> Option<CommentStatus> {
    Some(match s {
        "pending" => CommentStatus::Pending,
        "approved" => CommentStatus::Approved,
        "spam" => CommentStatus::Spam,
        "trash" => CommentStatus::Trash,
        _ => return None,
    })
}

/// A comment's moderation status. A row whose stored status is missing or unknown counts
/// as `pending`: it is not public (the island lists only `approved`), so it belongs in the
/// queue a moderator works through, never silently nowhere.
pub(super) fn status_of(obj: &Object) -> CommentStatus {
    str_field(obj, "status")
        .as_deref()
        .and_then(parse_status)
        .unwrap_or(CommentStatus::Pending)
}

/// The status remembered when the comment went to spam or the trash, if any.
pub(super) fn prior_of(obj: &Object) -> Option<CommentStatus> {
    match obj.get("meta") {
        Some(Value::Json(meta)) => meta
            .get(PRIOR_KEY)
            .and_then(serde_json::Value::as_str)
            .and_then(parse_status),
        _ => None,
    }
}

/// `meta` with the remembered prior status set to `prior` (or removed), keeping every
/// other key.
pub(super) fn meta_with_prior(obj: &Object, prior: Option<CommentStatus>) -> serde_json::Value {
    let mut meta = match obj.get("meta") {
        Some(Value::Json(j)) if j.is_object() => j.clone(),
        _ => serde_json::json!({}),
    };
    let map = meta
        .as_object_mut()
        .expect("meta is an object by construction above");
    match prior {
        Some(p) => {
            map.insert(PRIOR_KEY.to_owned(), serde_json::Value::from(p.as_str()));
        }
        None => {
            map.remove(PRIOR_KEY);
        }
    }
    meta
}

/// How many comments are in each status.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct CommentCounts {
    pub pending: usize,
    pub approved: usize,
    pub spam: usize,
    pub trash: usize,
}

impl CommentCounts {
    pub(super) fn tally<'a>(comments: impl IntoIterator<Item = &'a Object>) -> Self {
        let mut counts = Self::default();
        for obj in comments {
            match status_of(obj) {
                CommentStatus::Pending => counts.pending += 1,
                CommentStatus::Approved => counts.approved += 1,
                CommentStatus::Spam => counts.spam += 1,
                CommentStatus::Trash => counts.trash += 1,
            }
        }
        counts
    }
}

/// The post or page a comment was left on.
#[derive(Debug, Clone, Serialize)]
pub struct CommentTarget {
    /// `"post"` or `"page"`.
    pub kind: &'static str,
    pub id: u64,
    pub title: String,
    /// The public permalink (`/slug`, `/parent/child`), present only while the target is
    /// published: a link to an unpublished entry would 404.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One comment on the wire.
#[derive(Debug, Clone, Serialize)]
pub struct CommentRow {
    pub id: u64,
    pub status: &'static str,
    pub author_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_url: Option<String>,
    pub body: String,
    /// RFC3339 UTC.
    pub created_at: String,
    /// The comment this one replies to, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<u64>,
    /// `None` only for a comment whose post or page link is missing.
    pub on: Option<CommentTarget>,
}

/// Every stored comment.
pub(super) async fn load_all(state: &AppState) -> Result<Vec<Object>, AdminError> {
    Ok(state.store.scan(&TypeName::from(COMMENT_TYPE)).await?)
}

/// Newest first; `id` breaks ties so paging is stable.
pub(super) fn sort_newest_first(comments: &mut [Object]) {
    comments.sort_by(|a, b| {
        let key = |o: &Object| (datetime_field(o, "created_at").unwrap_or(i64::MIN), o.id);
        key(b).cmp(&key(a))
    });
}

/// Map `comments` to wire rows, resolving each one's target and parent in batched link
/// reads (three traversals and two object reads for the whole page, never per row).
pub(super) async fn to_rows(
    state: &AppState,
    comments: &[Object],
) -> Result<Vec<CommentRow>, AdminError> {
    if comments.is_empty() {
        return Ok(Vec::new());
    }
    let comment_type = TypeName::from(COMMENT_TYPE);
    let ids: Vec<ObjectId> = comments.iter().map(|c| c.id).collect();
    let posts = state
        .store
        .get_links_many(&comment_type, &ids, "post")
        .await?;
    let pages = state
        .store
        .get_links_many(&comment_type, &ids, "page")
        .await?;
    let parents = state
        .store
        .get_links_many(&comment_type, &ids, "parent")
        .await?;

    let post_ids: Vec<ObjectId> = posts.iter().filter_map(|l| l.first().copied()).collect();
    let page_ids: Vec<ObjectId> = pages.iter().filter_map(|l| l.first().copied()).collect();
    let post_objs = targets(state, POST_TYPE, &post_ids).await?;
    let page_objs = targets(state, PAGE_TYPE, &page_ids).await?;

    let rows = comments
        .iter()
        .zip(posts)
        .zip(pages)
        .zip(parents)
        .map(|(((obj, post), page), parent)| {
            let on = match (post.first(), page.first()) {
                (Some(id), _) => target(&post_objs, POST_TYPE, *id),
                (None, Some(id)) => target(&page_objs, PAGE_TYPE, *id),
                (None, None) => None,
            };
            row(obj, on, parent.first().map(|ObjectId(n)| *n))
        })
        .collect();
    Ok(rows)
}

/// The one wire row for `obj` (used after a single-comment write).
pub(super) async fn one_row(state: &AppState, obj: &Object) -> Result<CommentRow, AdminError> {
    let mut rows = to_rows(state, std::slice::from_ref(obj)).await?;
    Ok(rows.pop().expect("one comment maps to one row"))
}

/// Read the post or page rows `ids` (deduplicated), skipping any that vanished.
async fn targets(
    state: &AppState,
    type_name: &str,
    ids: &[ObjectId],
) -> Result<Vec<Object>, AdminError> {
    let mut unique = ids.to_vec();
    unique.sort();
    unique.dedup();
    if unique.is_empty() {
        return Ok(Vec::new());
    }
    Ok(state
        .store
        .get_many(&TypeName::from(type_name), &unique)
        .await?)
}

fn target(objs: &[Object], type_name: &'static str, id: ObjectId) -> Option<CommentTarget> {
    let obj = objs.iter().find(|o| o.id == id)?;
    let published = str_field(obj, "status").as_deref() == Some(Status::Published.as_str());
    let key_field = if type_name == PAGE_TYPE {
        "path"
    } else {
        "slug"
    };
    let url = published
        .then(|| str_field(obj, key_field))
        .flatten()
        .filter(|k| !k.is_empty())
        .map(|k| format!("/{k}"));
    Some(CommentTarget {
        kind: if type_name == PAGE_TYPE {
            "page"
        } else {
            "post"
        },
        id: id.0,
        title: str_field(obj, "title").unwrap_or_default(),
        url,
    })
}

fn row(obj: &Object, on: Option<CommentTarget>, parent_id: Option<u64>) -> CommentRow {
    CommentRow {
        id: obj.id.0,
        status: status_of(obj).as_str(),
        author_name: str_field(obj, "author_name").unwrap_or_default(),
        author_email: str_field(obj, "author_email").filter(|s| !s.is_empty()),
        author_url: str_field(obj, "author_url").filter(|s| !s.is_empty()),
        body: str_field(obj, "body")
            .filter(|s| !s.is_empty())
            .or_else(|| str_field(obj, "plaintext"))
            .unwrap_or_default(),
        created_at: datetime_field(obj, "created_at")
            .and_then(datetime_to_rfc3339)
            .unwrap_or_default(),
        parent_id,
        on,
    }
}
