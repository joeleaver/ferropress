//! The author-slug backfill (`ferropress_core::author_slug::backfill_author_slugs`): every
//! account without an author slug gets the first free one from its display name, oldest
//! first; an account that has one keeps it; a second run changes nothing.

use ferropress_core::USER_TYPE;
use ferropress_core::author_slug::{
    AUTHOR_SLUG_FIELD, SlugBackfill, add_author_slug, backfill_author_slugs,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};

use crate::{fields, s};

/// Create an account with the login `login`, the display name `name` (if any) and the author
/// slug `slug` (if any).
async fn account(
    store: &dyn RhypeStore,
    login: &str,
    name: Option<&str>,
    slug: Option<&str>,
) -> ObjectId {
    let mut f = fields([("slug", s(login)), ("uuid", s(&format!("uuid-{login}")))]);
    if let Some(name) = name {
        f.insert("display_name".to_owned(), s(name));
    }
    if let Some(slug) = slug {
        f.insert(AUTHOR_SLUG_FIELD.to_owned(), s(slug));
    }
    store
        .create(&TypeName::from(USER_TYPE), f)
        .await
        .expect("create account")
}

async fn slug_of(store: &dyn RhypeStore, id: ObjectId) -> Option<String> {
    match store
        .get(&TypeName::from(USER_TYPE), id)
        .await
        .expect("get account")
        .get(AUTHOR_SLUG_FIELD)
    {
        Some(Value::String(slug)) => Some(slug.clone()),
        _ => None,
    }
}

pub async fn backfill_gives_each_account_a_free_slug_from_its_display_name(store: &dyn RhypeStore) {
    let kept = account(store, "ada", Some("Ada Lovelace"), Some("ada-lovelace")).await;
    let twin = account(store, "ada2", Some("Ada Lovelace"), None).await;
    let other = account(store, "ada3", Some("Ada Lovelace"), None).await;
    let nameless = account(store, "secret-login", None, None).await;

    let first = backfill_author_slugs(store).await.expect("first backfill");
    assert_eq!(first, SlugBackfill { assigned: 3 });
    assert_eq!(slug_of(store, kept).await.as_deref(), Some("ada-lovelace"));
    assert_eq!(
        slug_of(store, twin).await.as_deref(),
        Some("ada-lovelace-2")
    );
    assert_eq!(
        slug_of(store, other).await.as_deref(),
        Some("ada-lovelace-3")
    );
    assert_eq!(
        slug_of(store, nameless).await.as_deref(),
        Some("author"),
        "never the login name"
    );

    let again = backfill_author_slugs(store).await.expect("second backfill");
    assert_eq!(again, SlugBackfill { assigned: 0 });

    // A new account takes the next free one.
    let mut f = fields([("slug", s("ada4")), ("display_name", s("Ada Lovelace"))]);
    add_author_slug(store, &mut f).await.expect("choose a slug");
    assert_eq!(f.get(AUTHOR_SLUG_FIELD), Some(&s("ada-lovelace-4")));
}
