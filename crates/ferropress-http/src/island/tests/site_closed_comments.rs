//! Comments closed on the whole site (`discussion.comments_open`): the endpoint refuses new
//! comments and replies on every entry, whatever each one's own setting, still lists the
//! approved ones, and says closed on every listing. Reopening the site leaves each entry's
//! own setting in force.

use super::closed_comments::{comment, comment_count, listing, set_open};
use super::*;
use crate::island::comments::COMMENTS_CLOSED_MESSAGE;
use ferropress_core::SETTING_TYPE;
use ferropress_core::comments_open::SITE_COMMENTS_OPEN_KEY;

/// Store the site's setting as the settings API does: the row's `value` is JSON text.
pub(super) async fn set_site_open(store: &Arc<dyn RhypeStore>, open: bool) {
    let ty = TypeName::from(SETTING_TYPE);
    let value = Value::String(open.to_string());
    let existing = store
        .scan(&ty)
        .await
        .expect("scan settings")
        .into_iter()
        .find(|row| row.get("key") == Some(&Value::String(SITE_COMMENTS_OPEN_KEY.to_owned())));
    match existing {
        Some(row) => {
            let mut patch: FieldMap = HashMap::new();
            patch.insert("value".to_owned(), value);
            store
                .update(&ty, row.id, patch)
                .await
                .expect("update the setting");
        }
        None => {
            let mut fields: FieldMap = HashMap::new();
            fields.insert(
                "key".to_owned(),
                Value::String(SITE_COMMENTS_OPEN_KEY.to_owned()),
            );
            fields.insert("value".to_owned(), value);
            fields.insert("autoload".to_owned(), Value::Bool(true));
            store.create(&ty, fields).await.expect("store the setting");
        }
    }
}

/// With the site closed, a post and a page whose own settings are open both refuse a new
/// comment and a reply with 403 and write nothing; their approved comments are still
/// listed, with the header saying closed.
#[tokio::test]
async fn a_closed_site_refuses_comments_and_replies_on_every_entry() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;
    let page = seed_page(&store, "about", Status::Published).await;
    let on_post = seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Reader",
        "first!",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    let on_page = seed_comment_on(
        &store,
        "page",
        page,
        CommentStatus::Approved,
        "Reader",
        "on the page",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    set_site_open(&store, false).await;

    for (slug, approved) in [("hello", on_post), ("about", on_page)] {
        for parent in [None, Some(approved)] {
            let (status, body) = post_json(&state, "/api/comments", comment(slug, parent)).await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{slug} refused ({parent:?}): {body}"
            );
            assert_eq!(body["error"], COMMENTS_CLOSED_MESSAGE, "{body}");
        }
        let (status, open, listed) = listing(&state, &format!("slug={slug}")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(open.as_deref(), Some("false"), "{slug}");
        assert_eq!(
            listed.as_array().expect("a bare array").len(),
            1,
            "{slug}: approved comments stay visible"
        );
    }
    assert_eq!(comment_count(&store).await, 2, "nothing was written");
}

/// Reopening the site lets an entry with no setting of its own take comments again, while
/// an entry its author closed stays closed: closing the site changed neither.
#[tokio::test]
async fn reopening_the_site_restores_each_entrys_own_setting() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "open-one", Status::Published).await;
    let closed = seed_post(&store, "closed-one", Status::Published).await;
    set_open(&store, POST_TYPE, closed, false).await;

    set_site_open(&store, false).await;
    let (status, _) = post_json(&state, "/api/comments", comment("open-one", None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the site is closed");

    set_site_open(&store, true).await;
    let (status, body) = post_json(&state, "/api/comments", comment("open-one", None)).await;
    assert_eq!(status, StatusCode::CREATED, "reopened: {body}");
    let (_, open, _) = listing(&state, "slug=open-one").await;
    assert_eq!(open.as_deref(), Some("true"));

    let (status, _) = post_json(&state, "/api/comments", comment("closed-one", None)).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "its own setting still closes it"
    );
    let (_, open, _) = listing(&state, "slug=closed-one").await;
    assert_eq!(open.as_deref(), Some("false"));
}
