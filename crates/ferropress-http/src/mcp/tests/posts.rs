//! Post tools end to end, and the roles they enforce (the admin's, unchanged).

use super::*;

#[tokio::test]
async fn a_post_created_in_markdown_and_published_is_served_on_the_site() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;

    let created = ok(
        &state,
        &token,
        "create_post",
        json!({
            "title": "Hello from an agent",
            "markdown": "First paragraph with **bold** text.\n\n## A heading\n\n- one\n- two\n",
        }),
    )
    .await;
    assert_eq!(created["status"], "draft");
    assert_eq!(created["slug"], "hello-from-an-agent");
    let id = created["id"].as_u64().unwrap();

    let (status, _) = public_get(&state, "/hello-from-an-agent").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a draft is not on the site");

    let published = ok(&state, &token, "publish_post", json!({ "id": id })).await;
    assert_eq!(published["status"], "published");
    assert!(published["published_at"].is_i64());

    let (status, html) = public_get(&state, "/hello-from-an-agent").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Hello from an agent"));
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(html.contains("A heading"));
}

#[tokio::test]
async fn get_post_reads_back_markdown_and_the_block_tree() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let markdown = "Some *emphasis* and `code`.\n\n> A quote.";
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Round trip", "markdown": markdown }),
    )
    .await["id"]
        .as_u64()
        .unwrap();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["title"], "Round trip");
    assert_eq!(post["content"]["markdown"], markdown);
    assert_eq!(post["content"]["markdown_complete"], true);
    assert_eq!(
        post["content"]["block_tree"]["blocks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        post.get("block_tree").is_none(),
        "the body lives under content"
    );
}

#[tokio::test]
async fn update_post_changes_only_what_it_is_given() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "editor").await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Before", "markdown": "Body stays.", "slug": "kept-slug" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();

    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "title": "After" }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["title"], "After");
    assert_eq!(post["slug"], "kept-slug");
    assert_eq!(post["status"], "draft");
    assert_eq!(post["content"]["markdown"], "Body stays.");

    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "markdown": "New body." }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["title"], "After");
    assert_eq!(post["content"]["markdown"], "New body.");
}

#[tokio::test]
async fn bad_input_is_a_tool_error_naming_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let (is_error, answer) = call(
        &state,
        &token,
        "create_post",
        json!({ "title": "T", "markdown": "Fine.\n\n<div>raw</div>\n" }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["error"], "invalid_input");
    assert_eq!(answer["field"], "markdown");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .starts_with("line 3: HTML block"),
        "{answer}"
    );

    // Valid Markdown a post can't hold is refused too, naming the block.
    let (is_error, answer) = call(
        &state,
        &token,
        "create_post",
        json!({ "title": "T", "markdown": "| a | b |\n|---|---|\n| 1 | 2 |\n" }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["field"], "markdown");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .starts_with("block 1: a table"),
        "{answer}"
    );

    let (is_error, answer) = call(
        &state,
        &token,
        "create_post",
        json!({ "title": "T", "markdown": "x", "block_tree": {"schema_version":1,"blocks":[]} }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["error"], "invalid_input");
}

#[tokio::test]
async fn an_author_cannot_publish_or_even_see_someone_elses_post() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = token_for(&store, "ann", "author").await;
    let bob = token_for(&store, "bob", "author").await;
    let editor = token_for(&store, "eve", "editor").await;

    let id = ok(
        &state,
        &ann,
        "create_post",
        json!({ "title": "Ann's draft" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();

    // Another author: the post is masked as not found, as in the admin.
    assert_eq!(
        refused(&state, &bob, "publish_post", json!({ "id": id })).await,
        "not_found"
    );
    assert_eq!(
        refused(&state, &bob, "get_post", json!({ "id": id })).await,
        "not_found"
    );
    let listed = ok(&state, &bob, "list_posts", json!({})).await;
    assert_eq!(listed["posts"].as_array().unwrap().len(), 0);

    // An editor may publish anyone's.
    let published = ok(&state, &editor, "publish_post", json!({ "id": id })).await;
    assert_eq!(published["status"], "published");
}

#[tokio::test]
async fn a_contributor_writes_drafts_but_cannot_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "cal", "contributor").await;
    let id = ok(&state, &token, "create_post", json!({ "title": "Pitch" })).await["id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        refused(&state, &token, "publish_post", json!({ "id": id })).await,
        "forbidden"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "create_post",
            json!({ "title": "Sneaky", "status": "published" })
        )
        .await,
        "forbidden"
    );
    // Submitting for review is a contributor's move.
    let pending = ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "status": "pending" }),
    )
    .await;
    assert_eq!(pending["status"], "pending");

    let subscriber = token_for(&store, "sub", "subscriber").await;
    assert_eq!(
        refused(&state, &subscriber, "create_post", json!({ "title": "x" })).await,
        "forbidden"
    );
}

#[tokio::test]
async fn schedule_unpublish_and_delete_move_the_status() {
    use ferropress_serve::scheduled::ManualScheduler;
    use ferropress_serve::{Clock, ManualTime, ScheduledPublisher};

    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    // Scheduling needs the scheduled publisher, as on a real server.
    let publisher = ScheduledPublisher::new(
        Arc::clone(&store),
        Arc::new(ManualScheduler::new()),
        Clock::manual(&ManualTime::at(now_millis())),
    );
    let state = state.with_scheduled_publisher(publisher);
    let token = token_for(&store, "ann", "author").await;
    let id = ok(&state, &token, "create_post", json!({ "title": "Later" })).await["id"]
        .as_u64()
        .unwrap();

    let scheduled = ok(
        &state,
        &token,
        "schedule_post",
        json!({ "id": id, "publish_date": "2999-01-01T09:00:00" }),
    )
    .await;
    assert_eq!(scheduled["status"], "scheduled");
    assert_eq!(scheduled["publish_date"], "2999-01-01T09:00:00");

    let draft = ok(&state, &token, "unpublish_post", json!({ "id": id })).await;
    assert_eq!(draft["status"], "draft");

    let trashed = ok(&state, &token, "delete_post", json!({ "id": id })).await;
    assert_eq!(trashed["status"], "trashed");
    let restored = ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "status": "draft" }),
    )
    .await;
    assert_eq!(restored["status"], "draft");
}
