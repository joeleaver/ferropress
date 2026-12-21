//! Comments on the static front page: at `/` the island names the page by its id (`page`), as
//! that page's head gives it, since the path names nothing there. Listing, posting and the
//! closed settings work as at the page's own address, and only a published page answers.

use super::closed_comments::{comment, comment_count, listing, set_open};
use super::site_closed_comments::set_site_open;
use super::*;
use crate::island::comments::COMMENTS_CLOSED_MESSAGE;
use ferropress_core::hook::{HookDispatcher, HookEvent};
use std::sync::Mutex;

/// A visitor's comment posted from `/`, on the page `page`.
fn from_root(page: ObjectId, parent: Option<ObjectId>) -> serde_json::Value {
    let mut body = comment("", parent);
    body.as_object_mut().expect("an object").remove("slug");
    body["page"] = serde_json::json!(page.0);
    body
}

/// A store with one published page, `welcome`, that has one approved comment.
async fn a_commented_page(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, ObjectId, ObjectId) {
    let (store, state) = boot_state(dir);
    let page = seed_page(&store, "welcome", Status::Published).await;
    let approved = seed_comment_on(
        &store,
        "page",
        page,
        CommentStatus::Approved,
        "Reader",
        "first!",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    (store, state, page, approved)
}

/// The page's id and its own path give the same thread, and a comment or a reply posted by
/// id joins it.
#[tokio::test]
async fn a_page_named_by_id_has_the_thread_it_has_at_its_own_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, page, approved) = a_commented_page(tmp.path()).await;

    let by_id = listing(&state, &format!("page={page}", page = page.0)).await;
    assert_eq!(by_id.0, StatusCode::OK);
    assert_eq!(by_id.1.as_deref(), Some("true"));
    assert_eq!(by_id.2[0]["body"], "first!");
    assert_eq!(by_id, listing(&state, "slug=welcome").await);

    for parent in [None, Some(approved)] {
        let (status, body) = post_json(&state, "/api/comments", from_root(page, parent)).await;
        assert_eq!(status, StatusCode::CREATED, "{parent:?}: {body}");
        approve(&store, ObjectId(body["id"].as_u64().expect("id"))).await;
    }
    let (_, _, listed) = listing(&state, "slug=welcome").await;
    assert_eq!(listed.as_array().expect("array").len(), 3, "{listed}");
}

/// Closed on the page itself or on the whole site: refused by id too, and still listed.
#[tokio::test]
async fn a_closed_front_page_refuses_comments_by_id() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, page, approved) = a_commented_page(tmp.path()).await;

    for site_wide in [false, true] {
        set_open(&store, PAGE_TYPE, page, site_wide).await;
        set_site_open(&store, !site_wide).await;
        for parent in [None, Some(approved)] {
            let (status, body) = post_json(&state, "/api/comments", from_root(page, parent)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "site-wide {site_wide}");
            assert_eq!(body["error"], COMMENTS_CLOSED_MESSAGE);
        }
        let (_, open, listed) = listing(&state, &format!("page={}", page.0)).await;
        assert_eq!(open.as_deref(), Some("false"), "site-wide {site_wide}");
        assert_eq!(listed.as_array().expect("array").len(), 1);
    }
    assert_eq!(comment_count(&store).await, 1, "nothing was written");
}

/// Records the `slug` each `comment.create` hook is given.
#[derive(Default)]
struct SeenSlugs(Mutex<Vec<serde_json::Value>>);

impl HookDispatcher for SeenSlugs {
    fn dispatch(&self, event: HookEvent) -> ferropress_core::Result<HookEvent> {
        let slug = event.payload["slug"].clone();
        self.0.lock().expect("lock").push(slug);
        Ok(event)
    }

    fn has_hooks(&self, name: &str) -> bool {
        name == "comment.create"
    }
}

/// The moderation hook gets the entry's own path however the request named it, and `page`
/// wins over a `slug` sent beside it.
#[tokio::test]
async fn the_hook_gets_the_pages_own_path_and_page_wins_over_slug() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, page, _) = a_commented_page(tmp.path()).await;
    seed_page(&store, "other", Status::Published).await;
    let seen = Arc::new(SeenSlugs::default());
    let state = state.with_hook_dispatcher(seen.clone());

    let mut both = from_root(page, None);
    both["slug"] = "other".into();
    for body in [from_root(page, None), comment("welcome", None), both] {
        let (status, created) = post_json(&state, "/api/comments", body).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
    }
    assert_eq!(*seen.0.lock().expect("lock"), ["welcome"; 3]);

    let (_, _, listed) = listing(&state, &format!("page={}&slug=other", page.0)).await;
    assert_eq!(listed[0]["body"], "first!", "{listed}");
}

/// An id is held to the same publish gate as a path, only a page's id names a page, and a request naming nothing (what an
/// island bundle from before `page` posts at `/`) stays a 400.
#[tokio::test]
async fn only_a_published_page_answers_to_its_id() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let draft = seed_page(&store, "draft", Status::Draft).await;
    let post = seed_post(&store, "a-post", Status::Published).await;

    for id in [draft, post, ObjectId(999_999)] {
        let (status, _) = get_json(&state, &format!("/api/comments?page={}", id.0)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{id:?}");
        let (status, _) = post_json(&state, "/api/comments", from_root(id, None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{id:?}");
    }
    let (status, _) = get_json(&state, "/api/comments?page=welcome").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_json(&state, "/api/comments", comment("", None)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(comment_count(&store).await, 0);
}
