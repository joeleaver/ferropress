//! The Redirects service, called directly as any admin surface (MCP) would: the capability
//! check, and each rule's error kind and field, without HTTP in between.

use std::collections::HashMap;
use std::sync::Arc;

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::role::Role;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{POST_TYPE, REDIRECT_TYPE};
use ferropress_store_embedded::EmbeddedStore;

use super::service::{self, RedirectInput};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

fn boot(dir: &std::path::Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    let state = AppState::new(Arc::clone(&store), blobs, theme);
    (store, state)
}

fn user(role: Role) -> AuthedUser {
    AuthedUser {
        id: ObjectId(1),
        role,
        username: "u".to_owned(),
        display_name: "U".to_owned(),
        credential: ferropress_core::actor::Credential::Session,
    }
}

fn input(from: &str, to: &str, status: Option<u32>) -> RedirectInput {
    RedirectInput {
        from_path: from.to_owned(),
        to_path: to.to_owned(),
        status_code: status,
    }
}

/// The rejection's (kind, field): `"400"`/`"409"` and the named field.
fn kind(err: AdminError) -> (&'static str, String) {
    match err {
        AdminError::Field { field, error } => match *error {
            AdminError::BadRequest(_) => ("400", field.into_owned()),
            AdminError::Conflict(_) => ("409", field.into_owned()),
            other => panic!("unexpected {other:?}"),
        },
        other => panic!("not attributed to a field: {other:?}"),
    }
}

#[tokio::test]
async fn only_an_administrator_may_use_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state) = boot(dir.path());
    for role in [
        Role::Subscriber,
        Role::Contributor,
        Role::Author,
        Role::Editor,
    ] {
        let who = user(role);
        assert!(matches!(
            service::list(&state, &who).await,
            Err(AdminError::Forbidden)
        ));
        assert!(matches!(
            service::create(&state, &who, input("/a", "/b", None)).await,
            Err(AdminError::Forbidden)
        ));
        assert!(matches!(
            service::update(&state, &who, 1, input("/a", "/b", None)).await,
            Err(AdminError::Forbidden)
        ));
        assert!(matches!(
            service::delete(&state, &who, 1).await,
            Err(AdminError::Forbidden)
        ));
    }
}

#[tokio::test]
async fn each_rule_names_its_kind_and_field() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = user(Role::Administrator);
    let mut post = HashMap::new();
    post.insert("slug".to_owned(), Value::String("live".to_owned()));
    post.insert("title".to_owned(), Value::String("Live".to_owned()));
    post.insert("status".to_owned(), Value::String("published".to_owned()));
    store
        .create(&TypeName::from(POST_TYPE), post)
        .await
        .expect("seed post");
    service::create(&state, &admin, input("/taken", "/b", None))
        .await
        .expect("first create");
    service::create(&state, &admin, input("/b", "/c", None))
        .await
        .expect("chain");

    let cases = [
        (input("old", "/x", None), ("400", "from_path")),
        (input("/", "/x", None), ("400", "from_path")),
        (input("/a?q", "/x", None), ("400", "from_path")),
        (input("/feed.xml", "/x", None), ("400", "from_path")),
        (input("/page/2", "/x", None), ("409", "from_path")),
        (input("/live", "/x", None), ("409", "from_path")),
        (input("/taken/", "/x", None), ("409", "from_path")),
        (input("/a", "x", None), ("400", "to_path")),
        (input("/a", "//x.test", None), ("400", "to_path")),
        (input("/a", "/a/", None), ("400", "to_path")),
        (input("/c", "/taken", None), ("400", "to_path")),
        (input("/a", "/x", Some(303)), ("400", "status_code")),
    ];
    for (case, want) in cases {
        let what = format!("{case:?}");
        let err = service::create(&state, &admin, case)
            .await
            .expect_err(&what);
        let (status, field) = kind(err);
        assert_eq!((status, field.as_str()), want, "{what}");
    }
    let rows = store
        .scan(&TypeName::from(REDIRECT_TYPE))
        .await
        .expect("scan");
    assert_eq!(rows.len(), 2, "no rejected input was stored");
}

#[tokio::test]
async fn missing_ids_are_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state) = boot(dir.path());
    let admin = user(Role::Administrator);
    assert!(matches!(
        service::update(&state, &admin, 424242, input("/a", "/b", None)).await,
        Err(AdminError::NotFound)
    ));
    assert!(matches!(
        service::delete(&state, &admin, 424242).await,
        Err(AdminError::NotFound)
    ));
}
