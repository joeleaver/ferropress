//! The publish-date backfill (`ferropress_core::publish::backfill_published_at`):
//! a Published post or page with no `published_at` gets its `created_at`;
//! nothing else is written, and a second run changes nothing.

use ferropress_core::publish::{PUBLISHED_AT, PublishBackfill, backfill_published_at};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};

use crate::{fields, s};

/// Create a `type_name` row with `status`, and optionally `created_at` and
/// `published_at` (epoch millis).
async fn row(
    store: &dyn RhypeStore,
    type_name: &str,
    slug: &str,
    status: &str,
    created_at: Option<i64>,
    published_at: Option<i64>,
) -> ObjectId {
    let mut f = fields([("slug", s(slug)), ("title", s(slug)), ("status", s(status))]);
    if let Some(ms) = created_at {
        f.insert("created_at".to_owned(), Value::DateTime(ms));
    }
    if let Some(ms) = published_at {
        f.insert(PUBLISHED_AT.to_owned(), Value::DateTime(ms));
    }
    store
        .create(&TypeName::from(type_name), f)
        .await
        .expect("create row")
}

/// The stored `published_at` of a row, read back through the store.
async fn date_of(store: &dyn RhypeStore, type_name: &str, id: ObjectId) -> Option<i64> {
    store
        .get(&TypeName::from(type_name), id)
        .await
        .expect("get row")
        .get(PUBLISHED_AT)
        .and_then(Value::as_datetime)
}

pub async fn backfill_dates_only_undated_published_rows(store: &dyn RhypeStore) {
    let undated_post = row(store, POST_TYPE, "undated", "published", Some(1_000), None).await;
    let dated_post = row(
        store,
        POST_TYPE,
        "dated",
        "published",
        Some(100),
        Some(5_000),
    )
    .await;
    let draft_post = row(store, POST_TYPE, "draft", "draft", Some(2_000), None).await;
    let private_post = row(store, POST_TYPE, "private", "private", Some(2_500), None).await;
    let no_created = row(store, POST_TYPE, "no-created", "published", None, None).await;
    let undated_page = row(store, PAGE_TYPE, "about", "published", Some(3_000), None).await;
    let pending_page = row(store, PAGE_TYPE, "pending", "pending", Some(4_000), None).await;

    let first = backfill_published_at(store).await.expect("first backfill");
    assert_eq!(
        first,
        PublishBackfill {
            scanned: 4,
            updated: 2,
            undatable: 1,
        }
    );

    // Undated Published rows take their creation time; a stored date stands.
    assert_eq!(date_of(store, POST_TYPE, undated_post).await, Some(1_000));
    assert_eq!(date_of(store, PAGE_TYPE, undated_page).await, Some(3_000));
    assert_eq!(date_of(store, POST_TYPE, dated_post).await, Some(5_000));
    // Nothing that is not Published is dated, and nothing is invented.
    assert_eq!(date_of(store, POST_TYPE, draft_post).await, None);
    assert_eq!(date_of(store, POST_TYPE, private_post).await, None);
    assert_eq!(date_of(store, PAGE_TYPE, pending_page).await, None);
    assert_eq!(date_of(store, POST_TYPE, no_created).await, None);

    // Idempotent: the second run writes nothing.
    let second = backfill_published_at(store).await.expect("second backfill");
    assert_eq!(
        second,
        PublishBackfill {
            scanned: 4,
            updated: 0,
            undatable: 1,
        }
    );
    assert_eq!(date_of(store, POST_TYPE, undated_post).await, Some(1_000));
}
