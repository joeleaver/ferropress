//! The newest approved comments on published content — the one query the Recent Comments
//! widget and the site comments feed (`/comments/feed`) share, so the two can never disagree on
//! which comments are public.

use std::sync::Arc;

use ferropress_core::error::Result;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{COMMENT_TYPE, CommentStatus, PAGE_TYPE, POST_TYPE};

use crate::content::str_field;
use crate::content_index::{ContentEntry, ContentIndex};

/// How many approved comments to resolve per batch while looking for `limit` on published
/// content.
const COMMENT_BATCH: usize = 50;

/// One public comment with what it was left on.
pub(crate) struct RecentComment {
    pub comment: Object,
    /// The registered user who wrote it, if any (else the guest `author_name` applies).
    pub user_id: Option<u64>,
    /// The published post or page it was left on.
    pub target: ContentEntry,
    /// That entry's type ([`POST_TYPE`] or [`PAGE_TYPE`]) and id.
    pub target_type: &'static str,
    pub target_id: u64,
}

/// The newest (by `created_at`, then id) approved comments whose post or page is published, at
/// most `limit`. Approved-ness is filtered BEFORE the cap, and a comment on an unpublished
/// target is skipped (never shown, never counted), so pending spam or a drafted post can never
/// crowd real comments out.
pub(crate) async fn recent_approved_comments(
    store: &Arc<dyn RhypeStore>,
    index: &ContentIndex,
    limit: usize,
) -> Result<Vec<RecentComment>> {
    let comment_type = TypeName::from(COMMENT_TYPE);
    let mut approved: Vec<Object> = store
        .scan(&comment_type)
        .await?
        .into_iter()
        .filter(|c| str_field(c, "status") == CommentStatus::Approved.as_str())
        .collect();
    approved.sort_by(|a, b| {
        let key = |o: &Object| {
            (
                o.get("created_at")
                    .and_then(Value::as_datetime)
                    .unwrap_or(i64::MIN),
                o.id,
            )
        };
        key(b).cmp(&key(a))
    });

    let mut out = Vec::new();
    if limit == 0 {
        return Ok(out);
    }
    for batch in approved.chunks(COMMENT_BATCH) {
        let ids: Vec<ObjectId> = batch.iter().map(|c| c.id).collect();
        let posts = store.get_links_many(&comment_type, &ids, "post").await?;
        let pages = store.get_links_many(&comment_type, &ids, "page").await?;
        let users = store.get_links_many(&comment_type, &ids, "author").await?;
        for (((comment, post), page), user) in batch.iter().zip(posts).zip(pages).zip(users) {
            let target = match (post.first(), page.first()) {
                (Some(id), _) => index.post(id.0).map(|entry| (entry, POST_TYPE, id.0)),
                (None, Some(id)) => index.page(id.0).map(|entry| (entry, PAGE_TYPE, id.0)),
                (None, None) => None,
            };
            let Some((target, target_type, target_id)) = target else {
                continue;
            };
            out.push(RecentComment {
                comment: comment.clone(),
                user_id: user.first().map(|id| id.0),
                target: target.clone(),
                target_type,
                target_id,
            });
            if out.len() == limit {
                return Ok(out);
            }
        }
    }
    Ok(out)
}
