//! Comment moderation API: auth and capability gates, the status-filtered list with its
//! counts and paging, every moderation action (including the refused moves), and the
//! trash-only permanent delete that keeps replies.

use ferropress_core::{COMMENT_TYPE, CommentStatus};

use super::*;

/// Seed a comment on `post` directly through the store, `created_at` minutes after epoch
/// so ordering is explicit.
async fn seed_comment(
    store: &Arc<dyn RhypeStore>,
    post: ObjectId,
    status: CommentStatus,
    author: &str,
    minute: i64,
    parent: Option<ObjectId>,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    f.insert("author_name".to_owned(), Value::String(author.to_owned()));
    f.insert(
        "author_email".to_owned(),
        Value::String(format!("{author}@example.test")),
    );
    f.insert(
        "body".to_owned(),
        Value::String(format!("said by {author}")),
    );
    f.insert("created_at".to_owned(), Value::DateTime(minute * 60_000));
    f.insert("post".to_owned(), Value::U64(post.0));
    if let Some(p) = parent {
        f.insert("parent".to_owned(), Value::U64(p.0));
    }
    store
        .create(&TypeName::from(COMMENT_TYPE), f)
        .await
        .expect("seed comment")
}

/// An Editor's session (the lowest role that moderates).
async fn editor(state: &AppState, store: &Arc<dyn RhypeStore>) -> String {
    seed_user(store, "ed", "hunter2hunter2", "editor").await;
    login_cookie(state, "ed").await
}

async fn act(
    state: &AppState,
    cookie: &str,
    id: ObjectId,
    action: &str,
) -> (StatusCode, serde_json::Value) {
    let uri = format!("/admin/api/comments/{}/{action}", id.0);
    do_json(state, "POST", &uri, cookie, None).await
}

/// The author names the public island lists for `slug`.
async fn public_authors(state: &AppState, slug: &str) -> Vec<String> {
    let req = Request::builder()
        .uri(format!("/api/comments?slug={slug}"))
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    to_json(resp)
        .await
        .as_array()
        .expect("a list")
        .iter()
        .map(|c| c["author_name"].as_str().unwrap().to_owned())
        .collect()
}

fn authors(page: &serde_json::Value) -> Vec<&str> {
    page["comments"]
        .as_array()
        .expect("comments array")
        .iter()
        .map(|c| c["author_name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn every_endpoint_needs_a_session_and_the_moderate_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;
    let c = seed_comment(&store, post, CommentStatus::Trash, "ann", 1, None).await;
    seed_user(&store, "au", "hunter2hunter2", "author").await;
    let author = login_cookie(&state, "au").await;

    let calls = [
        ("GET", "/admin/api/comments".to_owned()),
        ("GET", "/admin/api/comments/counts".to_owned()),
        ("POST", format!("/admin/api/comments/{}/approve", c.0)),
        ("DELETE", format!("/admin/api/comments/{}", c.0)),
    ];
    for (method, uri) in &calls {
        let (st, _) = do_json(&state, method, uri, "", None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{method} {uri} signed out");
        let (st, _) = do_json(&state, method, uri, &author, None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {uri} as an Author");
    }
    // Nothing changed.
    let still = store.get(&TypeName::from(COMMENT_TYPE), c).await.unwrap();
    assert_eq!(
        still.get("status"),
        Some(&Value::String("trash".to_owned()))
    );
}

#[tokio::test]
async fn list_filters_by_status_newest_first_with_target_and_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = editor(&state, &store).await;
    let live = seed_post(&store, "live", Status::Published).await;
    let draft = seed_post(&store, "later", Status::Draft).await;
    seed_comment(&store, live, CommentStatus::Pending, "old", 1, None).await;
    seed_comment(&store, draft, CommentStatus::Pending, "new", 3, None).await;
    seed_comment(&store, live, CommentStatus::Approved, "ok", 2, None).await;
    seed_comment(&store, live, CommentStatus::Spam, "junk", 4, None).await;

    // Default status is pending; newest first.
    let (st, page) = do_json(&state, "GET", "/admin/api/comments", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{page}");
    assert_eq!(page["status"], "pending");
    assert_eq!(authors(&page), ["new", "old"]);
    assert_eq!(page["total"], 2);
    assert_eq!(
        page["counts"],
        serde_json::json!({ "pending": 2, "approved": 1, "spam": 1, "trash": 0 })
    );
    let old = &page["comments"][1];
    assert_eq!(old["body"], "said by old");
    assert_eq!(old["author_email"], "old@example.test");
    assert_eq!(old["created_at"], "1970-01-01T00:01:00Z");
    assert_eq!(
        old["on"],
        serde_json::json!({ "kind": "post", "id": live.0, "title": "Title live", "url": "/live" })
    );
    // An unpublished target has a title but no public link.
    let new = &page["comments"][0];
    assert_eq!(new["on"]["title"], "Title later");
    assert!(new["on"].get("url").is_none(), "{new}");

    let (_, spam) = do_json(
        &state,
        "GET",
        "/admin/api/comments?status=spam",
        &cookie,
        None,
    )
    .await;
    assert_eq!(authors(&spam), ["junk"]);

    // Paging.
    let (_, p2) = do_json(
        &state,
        "GET",
        "/admin/api/comments?status=pending&per_page=1&page=2",
        &cookie,
        None,
    )
    .await;
    assert_eq!(authors(&p2), ["old"]);
    assert_eq!(p2["total"], 2);
    let (_, past) = do_json(&state, "GET", "/admin/api/comments?page=9", &cookie, None).await;
    assert!(authors(&past).is_empty());

    for bad in ["status=nope", "page=0", "per_page=0", "per_page=101"] {
        let (st, body) = do_json(
            &state,
            "GET",
            &format!("/admin/api/comments?{bad}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }

    let (st, counts) = do_json(&state, "GET", "/admin/api/comments/counts", &cookie, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(counts, page["counts"]);
}

#[tokio::test]
async fn approve_publishes_the_comment_and_unapprove_hides_it_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = editor(&state, &store).await;
    let post = seed_post(&store, "hello", Status::Published).await;
    let c = seed_comment(&store, post, CommentStatus::Pending, "ann", 1, None).await;
    assert!(public_authors(&state, "hello").await.is_empty());

    let (st, row) = act(&state, &cookie, c, "approve").await;
    assert_eq!(st, StatusCode::OK, "{row}");
    assert_eq!(row["status"], "approved");
    assert_eq!(row["id"], c.0);
    assert_eq!(public_authors(&state, "hello").await, ["ann"]);

    // Approving again is a no-op, not an error.
    let (st, row) = act(&state, &cookie, c, "approve").await;
    assert_eq!(
        (st, row["status"].as_str()),
        (StatusCode::OK, Some("approved"))
    );

    let (st, row) = act(&state, &cookie, c, "unapprove").await;
    assert_eq!(
        (st, row["status"].as_str()),
        (StatusCode::OK, Some("pending"))
    );
    assert!(public_authors(&state, "hello").await.is_empty());

    let (_, counts) = do_json(&state, "GET", "/admin/api/comments/counts", &cookie, None).await;
    assert_eq!(counts["pending"], 1);
}

#[tokio::test]
async fn spam_and_trash_restore_to_where_the_comment_was() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = editor(&state, &store).await;
    let post = seed_post(&store, "hello", Status::Published).await;
    let c = seed_comment(&store, post, CommentStatus::Approved, "ann", 1, None).await;

    let (_, row) = act(&state, &cookie, c, "spam").await;
    assert_eq!(row["status"], "spam");
    assert!(public_authors(&state, "hello").await.is_empty());
    // Out of spam only by restoring: approve is refused.
    let (st, body) = act(&state, &cookie, c, "approve").await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    let (_, row) = act(&state, &cookie, c, "restore").await;
    assert_eq!(row["status"], "approved", "back to where it was");
    assert_eq!(public_authors(&state, "hello").await, ["ann"]);

    let (_, row) = act(&state, &cookie, c, "trash").await;
    assert_eq!(row["status"], "trash");
    assert!(public_authors(&state, "hello").await.is_empty());
    for refused in ["approve", "unapprove", "spam"] {
        let (st, _) = act(&state, &cookie, c, refused).await;
        assert_eq!(st, StatusCode::CONFLICT, "{refused} from the trash");
    }
    let (_, row) = act(&state, &cookie, c, "restore").await;
    assert_eq!(row["status"], "approved");
    // Restore applies only to spam or trash.
    let (st, _) = act(&state, &cookie, c, "restore").await;
    assert_eq!(st, StatusCode::CONFLICT);
}

#[tokio::test]
async fn unknown_action_is_400_and_a_missing_comment_is_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = editor(&state, &store).await;
    let post = seed_post(&store, "hello", Status::Published).await;
    let c = seed_comment(&store, post, CommentStatus::Pending, "ann", 1, None).await;

    let (st, _) = act(&state, &cookie, c, "publish").await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = act(&state, &cookie, ObjectId(9_999_999), "approve").await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = do_json(
        &state,
        "DELETE",
        "/admin/api/comments/9999999",
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_is_trash_only_and_keeps_the_replies() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = editor(&state, &store).await;
    let post = seed_post(&store, "hello", Status::Published).await;
    let root = seed_comment(&store, post, CommentStatus::Approved, "root", 1, None).await;
    let mid = seed_comment(&store, post, CommentStatus::Approved, "mid", 2, Some(root)).await;
    let leaf = seed_comment(&store, post, CommentStatus::Approved, "leaf", 3, Some(mid)).await;
    let uri = format!("/admin/api/comments/{}", mid.0);

    let (st, body) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::CONFLICT, "not in the trash yet: {body}");

    act(&state, &cookie, mid, "trash").await;
    let (st, _) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = act(&state, &cookie, mid, "restore").await;
    assert_eq!(st, StatusCode::NOT_FOUND, "gone for good");

    // The reply survived the delete (no cascade) and now hangs off the deleted
    // comment's parent.
    let (_, page) = do_json(
        &state,
        "GET",
        "/admin/api/comments?status=approved",
        &cookie,
        None,
    )
    .await;
    assert_eq!(authors(&page), ["leaf", "root"]);
    assert_eq!(page["comments"][0]["id"], leaf.0);
    assert_eq!(page["comments"][0]["parent_id"], root.0);
    assert_eq!(public_authors(&state, "hello").await, ["root", "leaf"]);
}
