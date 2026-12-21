//! The content index kept current off the change feed: hrefs and titles, publish dates and
//! the neighbour order.

use super::*;
use ferropress_core::value::ObjectId;
use serde_json::json;

fn change(kind: ChangeKind, type_name: &str, id: u64, fields: Option<serde_json::Value>) -> Change {
    Change {
        version: 1,
        kind,
        type_name: TypeName::from(type_name),
        object_id: ObjectId(id),
        fields,
        origin: None,
    }
}

#[test]
fn post_publish_dates_follow_the_change_feed() {
    let handle = ContentIndexHandle::default();
    let in_2024 = |at: i64| (1_704_067_200_000..1_735_689_600_000).contains(&at);
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        1,
        Some(json!({"status": "published", "slug": "a", "published_at": "2024-03-15T12:00:00Z"})),
    ));
    // No slug, so no href — but it still counts in its period.
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        2,
        Some(json!({"status": "published", "published_at": "2024-06-01T00:00:00Z"})),
    ));
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        3,
        Some(json!({"status": "draft", "slug": "c", "published_at": "2024-06-01T00:00:00Z"})),
    ));
    assert_eq!(handle.current().count_posts_published(in_2024), 2);
    // Moving a post out of the period, unpublishing one, deleting one.
    handle.apply_content_change(&change(
        ChangeKind::Update,
        POST_TYPE,
        1,
        Some(json!({"status": "published", "slug": "a", "published_at": "2023-01-01T00:00:00Z"})),
    ));
    assert_eq!(handle.current().count_posts_published(in_2024), 1);
    handle.apply_content_change(&change(ChangeKind::Delete, POST_TYPE, 2, None));
    assert_eq!(handle.current().count_posts_published(in_2024), 0);
    assert_eq!(handle.current().count_posts_published(|_| true), 1);
    // A page never counts.
    handle.apply_content_change(&change(
        ChangeKind::Create,
        PAGE_TYPE,
        9,
        Some(json!({"status": "published", "path": "p", "published_at": "2024-03-15T12:00:00Z"})),
    ));
    assert_eq!(handle.current().count_posts_published(in_2024), 0);
}

#[test]
fn post_and_page_ids_do_not_collide() {
    let mut index = ContentIndex::default();
    index.upsert(
        POST_TYPE,
        1,
        ContentEntry {
            href: "/a-post".to_owned(),
            title: "A Post".to_owned(),
        },
    );
    index.upsert(
        PAGE_TYPE,
        1,
        ContentEntry {
            href: "/a-page".to_owned(),
            title: "A Page".to_owned(),
        },
    );
    assert_eq!(index.post(1).unwrap().href, "/a-post");
    assert_eq!(index.page(1).unwrap().href, "/a-page");
}

#[test]
fn published_post_upserts_and_keys_on_slug() {
    let handle = ContentIndexHandle::default();
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        7,
        Some(json!({"status": "published", "slug": "hello", "title": "Hello"})),
    ));
    let e = handle.current().post(7).cloned().expect("post indexed");
    assert_eq!(e.href, "/hello");
    assert_eq!(e.title, "Hello");
}

#[test]
fn published_page_keys_on_the_materialized_path() {
    let handle = ContentIndexHandle::default();
    handle.apply_content_change(&change(
        ChangeKind::Update,
        PAGE_TYPE,
        3,
        Some(json!({"status": "published", "path": "about/team", "slug": "team", "title": "The Team"})),
    ));
    let e = handle.current().page(3).cloned().expect("page indexed");
    assert_eq!(
        e.href, "/about/team",
        "a page keys on its nested path, not its slug"
    );
}

#[test]
fn unpublishing_removes_the_entry() {
    let handle = ContentIndexHandle::default();
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        7,
        Some(json!({"status": "published", "slug": "hello", "title": "Hello"})),
    ));
    assert!(handle.current().post(7).is_some());
    // Update to draft → the target must stop resolving.
    handle.apply_content_change(&change(
        ChangeKind::Update,
        POST_TYPE,
        7,
        Some(json!({"status": "draft", "slug": "hello", "title": "Hello"})),
    ));
    assert!(handle.current().post(7).is_none());
}

#[test]
fn delete_forgets_the_id() {
    let handle = ContentIndexHandle::default();
    handle.apply_content_change(&change(
        ChangeKind::Create,
        PAGE_TYPE,
        5,
        Some(json!({"status": "published", "path": "faq", "title": "FAQ"})),
    ));
    handle.apply_content_change(&change(ChangeKind::Delete, PAGE_TYPE, 5, None));
    assert!(handle.current().page(5).is_none());
}

#[test]
fn a_rename_reflects_without_a_menu_edit() {
    // The whole point: only the id is stored on the menu item; a target rename
    // updates the index (href + title) so the menu tracks it with no menu write.
    let handle = ContentIndexHandle::default();
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        7,
        Some(json!({"status": "published", "slug": "old", "title": "Old"})),
    ));
    handle.apply_content_change(&change(
        ChangeKind::Update,
        POST_TYPE,
        7,
        Some(json!({"status": "published", "slug": "new", "title": "New Title"})),
    ));
    let e = handle.current().post(7).cloned().unwrap();
    assert_eq!(e.href, "/new");
    assert_eq!(e.title, "New Title");
}

#[test]
fn an_unrelated_update_is_a_no_op_snapshot() {
    let handle = ContentIndexHandle::default();
    handle.apply_content_change(&change(
        ChangeKind::Create,
        POST_TYPE,
        1,
        Some(json!({"status": "published", "slug": "x", "title": "X"})),
    ));
    let before = handle.current();
    // Same href + title → no swap.
    handle.apply_content_change(&change(
        ChangeKind::Update,
        POST_TYPE,
        1,
        Some(json!({"status": "published", "slug": "x", "title": "X"})),
    ));
    assert!(
        Arc::ptr_eq(&before, &handle.current()),
        "an update that changes neither href nor title must not swap the snapshot",
    );
}

#[test]
fn a_non_content_change_is_ignored() {
    let handle = ContentIndexHandle::default();
    let before = handle.current();
    handle.apply_content_change(&change(
        ChangeKind::Update,
        "User",
        1,
        Some(json!({"display_name": "Ada"})),
    ));
    assert!(Arc::ptr_eq(&before, &handle.current()));
}

/// A published post with no publish instant lists last, as the listing sorts it, and a
/// slugless one, having no permalink, is no one's neighbour.
#[test]
fn neighbours_follow_the_listing_order() {
    let handle = ContentIndexHandle::default();
    let post = |id, fields| {
        handle.apply_content_change(&change(ChangeKind::Create, POST_TYPE, id, Some(fields)));
    };
    post(
        1,
        json!({"status": "published", "slug": "undated", "title": "U"}),
    );
    post(
        2,
        json!({"status": "published", "slug": "old", "title": "O", "published_at": "2024-01-01T00:00:00Z"}),
    );
    post(
        3,
        json!({"status": "published", "title": "No slug", "published_at": "2024-02-01T00:00:00Z"}),
    );
    post(
        4,
        json!({"status": "published", "slug": "new", "title": "N", "published_at": "2024-03-01T00:00:00Z"}),
    );
    let index = handle.current();
    let hrefs = |n: PostNeighbours<'_>| {
        (
            n.older.map(|e| e.href.clone()),
            n.newer.map(|e| e.href.clone()),
        )
    };
    assert_eq!(
        hrefs(index.post_neighbours(1, None)),
        (None, Some("/old".to_owned()))
    );
    assert_eq!(
        hrefs(index.post_neighbours(2, None)),
        (Some("/undated".to_owned()), Some("/new".to_owned()))
    );
    assert_eq!(
        hrefs(index.post_neighbours(4, None)),
        (Some("/old".to_owned()), None)
    );
    // An unindexed post (a draft's preview) is placed by the instant it carries.
    assert_eq!(
        hrefs(index.post_neighbours(9, Some(rfc3339_to_millis("2024-02-15T00:00:00Z").unwrap()))),
        (Some("/old".to_owned()), Some("/new".to_owned()))
    );
    assert_eq!(hrefs(index.post_neighbours(9, None)), (None, None));
}

/// Seed a post with `status`, by `author` when given.
async fn seed_authored(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    status: &str,
    author: Option<ObjectId>,
) -> ObjectId {
    let mut fields = ferropress_core::value::FieldMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert("status".to_owned(), Value::String(status.to_owned()));
    let id = store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seed post");
    if let Some(author) = author {
        let edge = Edge {
            type_name: TypeName::from(POST_TYPE),
            id,
            field: "author".to_owned(),
        };
        store
            .link(&edge, author, Default::default())
            .await
            .expect("link the author");
    }
    id
}

#[tokio::test]
async fn each_authors_published_posts_are_counted_at_load_and_off_the_feed() {
    let store: Arc<dyn RhypeStore> = Arc::new(
        ferropress_store_embedded::EmbeddedStore::open_in_memory().expect("open in-memory store"),
    );
    let user = |name: &str| {
        let mut fields = ferropress_core::value::FieldMap::new();
        fields.insert("display_name".to_owned(), Value::String(name.to_owned()));
        fields
    };
    let users = TypeName::from(ferropress_core::USER_TYPE);
    let ada = store.create(&users, user("Ada")).await.expect("ada");
    let grace = store.create(&users, user("Grace")).await.expect("grace");
    let one = seed_authored(&store, "one", "published", Some(ada)).await;
    seed_authored(&store, "two", "published", Some(ada)).await;
    seed_authored(&store, "draft", "draft", Some(grace)).await;
    seed_authored(&store, "nobody", "published", None).await;

    let handle = ContentIndexHandle::new(load_content_index(&store).await.expect("load"));
    assert_eq!(handle.current().posts_by_author(ada.0), 2);
    assert_eq!(
        handle.current().posts_by_author(grace.0),
        0,
        "a draft is not counted"
    );
    assert_eq!(handle.current().posts_of_author(ada.0).len(), 2);

    // A new published post by Grace: its link is read when its change arrives.
    let three = seed_authored(&store, "three", "published", Some(grace)).await;
    let created = change(
        ChangeKind::Create,
        POST_TYPE,
        three.0,
        Some(json!({"status": "published", "slug": "three"})),
    );
    handle.apply_content_change(&created);
    assert!(
        handle
            .set_post_author(&store, &created)
            .await
            .expect("read")
    );
    assert_eq!(handle.current().posts_by_author(grace.0), 1);
    assert!(
        !handle
            .set_post_author(&store, &created)
            .await
            .expect("read"),
        "the same author again changes nothing"
    );

    // Reassigned to Grace, then unpublished, then deleted.
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: one,
        field: "author".to_owned(),
    };
    store.unlink(&edge, ada).await.expect("unlink");
    store
        .link(&edge, grace, Default::default())
        .await
        .expect("link");
    let updated = change(
        ChangeKind::Update,
        POST_TYPE,
        one.0,
        Some(json!({"status": "published", "slug": "one"})),
    );
    handle.apply_content_change(&updated);
    handle
        .set_post_author(&store, &updated)
        .await
        .expect("read");
    assert_eq!(handle.current().posts_by_author(ada.0), 1);
    assert_eq!(handle.current().posts_by_author(grace.0), 2);
    let unpublished = change(
        ChangeKind::Update,
        POST_TYPE,
        one.0,
        Some(json!({"status": "draft", "slug": "one"})),
    );
    handle.apply_content_change(&unpublished);
    assert!(
        !handle
            .set_post_author(&store, &unpublished)
            .await
            .expect("no read")
    );
    assert_eq!(handle.current().posts_by_author(grace.0), 1);
    handle.apply_content_change(&change(ChangeKind::Delete, POST_TYPE, three.0, None));
    assert_eq!(handle.current().posts_by_author(grace.0), 0);
    assert!(handle.current().posts_of_author(grace.0).is_empty());
}
