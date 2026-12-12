//! A store written by a release whose typed links to `Media` were `@on_delete(remove)`,
//! opened by this one: the delete policy comes from the SDL the store is opened with, not
//! from the catalog on disk, so a featured image linked before the upgrade blocks its
//! media's delete after it, and the open adds the `MediaUsage` type.

use ferropress_core::error::CoreError;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{MEDIA_TYPE, MEDIA_USAGE_TYPE};
use ferropress_store_embedded::EmbeddedStore;
use rhypedb_engine::database::{Database, OpenOptions};

/// The schema as the release before the media delete guard had it.
fn previous_sdl() -> String {
    let sdl = ferropress_schema_sdl::SCHEMA_SDL.replace(
        "featured_media: Media @on_delete(deny)",
        "featured_media: Media @on_delete(remove)",
    );
    let start = sdl
        .find("type MediaUsage {")
        .expect("MediaUsage in the SDL");
    let end = start + sdl[start..].find("}\n").expect("end of MediaUsage") + 2;
    format!("{}{}", &sdl[..start], &sdl[end..])
}

#[tokio::test]
async fn a_link_made_before_the_upgrade_denies_the_delete_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let (post, media) = {
        let schema = rhypedb_schema::parser::parse_schema(&previous_sdl()).unwrap();
        assert!(!schema.types.contains_key(MEDIA_USAGE_TYPE));
        let db = Database::open_with_options(schema, dir.path(), OpenOptions::default()).unwrap();
        let post = db.create("Post", Default::default()).unwrap().id;
        let media = db.create("Media", Default::default()).unwrap().id;
        db.link("Post", post, "featured_media", media, None)
            .unwrap();
        (post, media)
    };

    let store = EmbeddedStore::open(dir.path()).unwrap();
    store
        .scan(&TypeName::from(MEDIA_USAGE_TYPE))
        .await
        .expect("the open added MediaUsage");
    match store
        .delete(&TypeName::from(MEDIA_TYPE), ObjectId(media))
        .await
    {
        Err(CoreError::DeleteDenied {
            by_type, by_field, ..
        }) => assert_eq!(
            (by_type.as_str(), by_field.as_str()),
            ("Post", "featured_media")
        ),
        other => panic!("expected DeleteDenied, got {other:?} (post {post})"),
    }
}
