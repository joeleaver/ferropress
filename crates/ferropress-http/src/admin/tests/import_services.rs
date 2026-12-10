//! The service functions an import writes through: creating a post or page in someone
//! else's name, `private` as a first status, setting an entry's author, and a moderator's
//! comment create and edit. Each is gated by a capability, as every admin write is.

use super::*;
use crate::admin::authorship::set_author;
use crate::admin::comments::create::{self as comment_create, CommentOn, CommentText, NewComment};
use crate::admin::{AdminError, AuthedUser, pages, posts};
use ferropress_core::CommentStatus;
use ferropress_core::actor::Credential;
use ferropress_core::role::Role;

fn acting(id: ObjectId, role: Role) -> AuthedUser {
    AuthedUser {
        id,
        role,
        username: format!("u{}", id.0),
        display_name: "U".to_owned(),
        credential: Credential::Cli,
    }
}

fn post_body(slug: &str, status: &str) -> posts::CreateRequest {
    serde_json::from_value(serde_json::json!({
        "title": slug, "slug": slug, "status": status,
        "block_tree": fixtures::one_paragraph("hi"),
    }))
    .expect("post create request")
}

fn page_body(slug: &str, status: &str) -> pages::CreateRequest {
    serde_json::from_value(serde_json::json!({
        "title": slug, "slug": slug, "status": status,
        "block_tree": fixtures::one_paragraph("hi"),
    }))
    .expect("page create request")
}

async fn author_link(store: &Arc<dyn RhypeStore>, ty: &str, id: u64) -> Vec<ObjectId> {
    store
        .get_links(&Edge {
            type_name: TypeName::from(ty),
            id: ObjectId(id),
            field: "author".to_owned(),
        })
        .await
        .expect("author links")
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

#[tokio::test]
async fn an_editor_creates_in_another_users_name_and_an_author_may_not() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let editor = fixtures::seed_user(&store, "ed", "pw", "editor").await;
    let writer = fixtures::seed_user(&store, "wr", "pw", "author").await;
    let ed = acting(editor, Role::Editor);

    let post = posts::service::create_by(&state, &ed, post_body("p1", "published"), writer)
        .await
        .expect("editor publishes in the writer's name");
    assert_eq!(author_link(&store, POST_TYPE, post.id).await, vec![writer]);
    let page = pages::service::create_by(&state, &ed, page_body("pg1", "draft"), writer)
        .await
        .expect("editor drafts a page in the writer's name");
    assert_eq!(author_link(&store, PAGE_TYPE, page.id).await, vec![writer]);

    let wr = acting(writer, Role::Author);
    let refused = posts::service::create_by(&state, &wr, post_body("p2", "draft"), editor).await;
    assert!(
        matches!(refused, Err(AdminError::Forbidden)),
        "{:?}",
        refused.as_ref().err()
    );
    // One's own name needs nothing more than creating does.
    posts::service::create_by(&state, &wr, post_body("p3", "published"), writer)
        .await
        .expect("an author publishes their own");
}

#[tokio::test]
async fn an_unknown_author_is_a_field_error_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let editor = fixtures::seed_user(&store, "ed", "pw", "editor").await;
    let ed = acting(editor, Role::Editor);
    let err = posts::service::create_by(&state, &ed, post_body("p1", "draft"), ObjectId(9_999))
        .await
        .err()
        .expect("no such user");
    assert!(
        matches!(&err, AdminError::Field { field, .. } if field == "author"),
        "{err:?}"
    );
    let posts = store.scan(&TypeName::from(POST_TYPE)).await.expect("scan");
    assert!(posts.is_empty());
}

#[tokio::test]
async fn private_is_a_first_status_gated_as_a_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let author = fixtures::seed_user(&store, "au", "pw", "author").await;
    let contributor = fixtures::seed_user(&store, "co", "pw", "contributor").await;

    let made = posts::service::create(
        &state,
        &acting(author, Role::Author),
        post_body("p", "private"),
    )
    .await
    .expect("an author may create a private post");
    assert_eq!(made.status, "private");
    let page = pages::service::create(
        &state,
        &acting(author, Role::Author),
        page_body("pg", "private"),
    )
    .await
    .expect("and a private page");
    assert_eq!(page.status, "private");
    let refused = posts::service::create(
        &state,
        &acting(contributor, Role::Contributor),
        post_body("c", "private"),
    )
    .await;
    assert!(
        matches!(refused, Err(AdminError::Forbidden)),
        "{:?}",
        refused.as_ref().err()
    );
    let trashed = posts::service::create(
        &state,
        &acting(author, Role::Author),
        post_body("t", "trashed"),
    )
    .await;
    assert!(trashed.is_err(), "a post is never born trashed");
}

#[tokio::test]
async fn set_author_moves_the_byline_and_needs_others_rights() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let editor = fixtures::seed_user(&store, "ed", "pw", "editor").await;
    let writer = fixtures::seed_user(&store, "wr", "pw", "author").await;
    let ed = acting(editor, Role::Editor);
    let post = posts::service::create(&state, &ed, post_body("p", "published"))
        .await
        .expect("create");

    set_author(&state, &ed, POST_TYPE, post.id, writer)
        .await
        .expect("editor reassigns");
    assert_eq!(author_link(&store, POST_TYPE, post.id).await, vec![writer]);
    let refused = set_author(
        &state,
        &acting(writer, Role::Author),
        POST_TYPE,
        post.id,
        editor,
    )
    .await;
    assert!(
        matches!(refused, Err(AdminError::Forbidden)),
        "{:?}",
        refused.as_ref().err()
    );
    assert_eq!(author_link(&store, POST_TYPE, post.id).await, vec![writer]);
}

fn text(name: &str, body: &str) -> CommentText {
    CommentText {
        author_name: name.to_owned(),
        author_email: Some("ann@example.test".to_owned()),
        author_url: Some("https://ann.example".to_owned()),
        author_ip: Some("192.0.2.1".to_owned()),
        user: None,
        body: body.to_owned(),
    }
}

#[tokio::test]
async fn a_moderator_adds_comments_in_any_status_with_their_date_and_thread() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let editor = fixtures::seed_user(&store, "ed", "pw", "editor").await;
    let ed = acting(editor, Role::Editor);
    let draft = fixtures::seed_post(&store, "draft", Status::Draft).await;
    let other = fixtures::seed_post(&store, "other", Status::Published).await;

    let top = comment_create::create(
        &state,
        &ed,
        NewComment {
            on: CommentOn::Post(draft.0),
            parent: None,
            text: text("Ann", "First.\n\nSecond paragraph."),
            status: CommentStatus::Approved,
            created_at: Some(1_000_000),
        },
    )
    .await
    .expect("a comment on a draft");
    assert_eq!(top.status, "approved");
    assert_eq!(top.body, "First.\n\nSecond paragraph.");
    assert!(
        top.created_at.starts_with("1970-01-01T00:16:40"),
        "{}",
        top.created_at
    );

    let reply = comment_create::create(
        &state,
        &ed,
        NewComment {
            on: CommentOn::Post(draft.0),
            parent: Some(top.id),
            text: CommentText {
                user: Some(editor),
                ..text("Ed", "Reply")
            },
            status: CommentStatus::Spam,
            created_at: None,
        },
    )
    .await
    .expect("a reply");
    assert_eq!(reply.parent_id, Some(top.id));
    assert_eq!(reply.status, "spam");

    // A parent on another post is refused.
    let err = comment_create::create(
        &state,
        &ed,
        NewComment {
            on: CommentOn::Post(other.0),
            parent: Some(top.id),
            text: text("Bo", "x"),
            status: CommentStatus::Pending,
            created_at: None,
        },
    )
    .await
    .err()
    .expect("cross-post parent");
    assert!(
        matches!(&err, AdminError::Field { field, .. } if field == "parent"),
        "{err:?}"
    );
}

#[tokio::test]
async fn comment_fields_follow_the_visitor_rules_and_the_gate_is_moderation() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let editor = fixtures::seed_user(&store, "ed", "pw", "editor").await;
    let writer = fixtures::seed_user(&store, "wr", "pw", "author").await;
    let post = fixtures::seed_post(&store, "p", Status::Published).await;
    let new = |t: CommentText| NewComment {
        on: CommentOn::Post(post.0),
        parent: None,
        text: t,
        status: CommentStatus::Approved,
        created_at: None,
    };

    let forbidden =
        comment_create::create(&state, &acting(writer, Role::Author), new(text("A", "b"))).await;
    assert!(
        matches!(forbidden, Err(AdminError::Forbidden)),
        "{:?}",
        forbidden.as_ref().err()
    );

    let ed = acting(editor, Role::Editor);
    let bad_url = CommentText {
        author_url: Some("javascript:alert(1)".to_owned()),
        ..text("A", "b")
    };
    let err = comment_create::create(&state, &ed, new(bad_url))
        .await
        .err()
        .expect("bad url");
    assert!(
        matches!(&err, AdminError::Field { field, .. } if field == "author_url"),
        "{err:?}"
    );
    let no_user = CommentText {
        user: Some(ObjectId(9_999)),
        ..text("A", "b")
    };
    let err = comment_create::create(&state, &ed, new(no_user))
        .await
        .err()
        .expect("no user");
    assert!(
        matches!(&err, AdminError::Field { field, .. } if field == "user"),
        "{err:?}"
    );
    assert!(
        store
            .scan(&TypeName::from(ferropress_core::COMMENT_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn editing_a_comment_rewrites_its_text_and_clears_dropped_fields() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = harness::boot(dir.path());
    let editor = fixtures::seed_user(&store, "ed", "pw", "editor").await;
    let ed = acting(editor, Role::Editor);
    let post = fixtures::seed_post(&store, "p", Status::Published).await;
    let made = comment_create::create(
        &state,
        &ed,
        NewComment {
            on: CommentOn::Post(post.0),
            parent: None,
            text: CommentText {
                user: Some(editor),
                ..text("Ann", "Old")
            },
            status: CommentStatus::Approved,
            created_at: Some(5_000),
        },
    )
    .await
    .expect("create");

    let edited = comment_create::edit(
        &state,
        &ed,
        made.id,
        CommentText {
            author_name: "Ann B".to_owned(),
            body: "New".to_owned(),
            ..CommentText::default()
        },
    )
    .await
    .expect("edit");
    assert_eq!(edited.author_name, "Ann B");
    assert_eq!(edited.body, "New");
    assert_eq!(edited.author_url, None);
    assert_eq!(edited.status, "approved");
    assert_eq!(edited.created_at, made.created_at);
    let author = store
        .get_links(&Edge {
            type_name: TypeName::from(ferropress_core::COMMENT_TYPE),
            id: ObjectId(made.id),
            field: "author".to_owned(),
        })
        .await
        .unwrap();
    assert!(author.is_empty(), "the account link is cleared too");
}
