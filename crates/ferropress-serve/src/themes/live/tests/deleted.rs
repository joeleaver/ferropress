//! A store-owned theme's id is its own (section 3.7, history section 11.6): a folder that
//! shares it never stands in for the theme. A deleted one: every instance stops serving it
//! once the delete reaches it on the change feed, the folder stays hidden, and a restore
//! serves its live revision again. One none of whose revisions loads, or a new one whose
//! bytes are not stored yet, hides the folder too.

use super::*;
use crate::themes::stored::tests::{CSS, lineage};
use crate::themes::stored::{LocalThemes, NewLineage, Origin, blob_key};
use ferropress_core::ports::BlobStore;

/// The stylesheet the stored theme serves, which the [`Image`]'s folder does not have.
const STORED_CSS: &[u8] = b"body { color: teal; } /* stored */\n";

/// Whether `instance` registers [`THEME`] at all, and if so the stylesheet it serves (its
/// live file, whatever version is asked for).
fn css_served(instance: &Instance) -> Option<Vec<u8>> {
    instance.handle.settings_of(THEME)?;
    let served = instance.handle.asset_for(THEME, "any", CSS_ASSET)?;
    Some(served.asset.bytes.to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deleted_store_owned_theme_hides_the_folder_of_its_id_until_restored() {
    // A store-owned theme whose id a folder on this instance shares (a folder deployed after
    // the theme was made); the site uses the built-in, so the theme may be deleted.
    let h = Harness::embedded().await;
    let mut store_owned = lineage(THEME);
    store_owned.origin = Origin::Store;
    store_owned.meta.base_hash = String::new();
    h.themes
        .create_lineage(&store_owned, &files_with(&[(CSS, STORED_CSS)]))
        .await
        .expect("create the store-owned theme");
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    assert_eq!(
        css_served(&a).as_deref(),
        Some(STORED_CSS),
        "the stored theme, not the folder"
    );

    h.themes
        .delete_theme(&h.admin, THEME, &LocalThemes::default())
        .await
        .expect("delete the theme");
    wait_until("the deleted theme is no longer served", || async {
        css_served(&a).is_none().then_some(())
    })
    .await;
    // An instance that boots while the theme is deleted hides the folder too.
    let b = Instance::start(&h, &image.path()).await;
    assert!(
        css_served(&b).is_none(),
        "booted while deleted, the folder stays hidden"
    );

    h.themes
        .restore_theme(&h.admin, THEME)
        .await
        .expect("restore the theme");
    wait_until("the restored theme is served again", || async {
        (css_served(&a).as_deref() == Some(STORED_CSS)).then_some(())
    })
    .await;
    wait_until(
        "the instance booted while deleted serves it again",
        || async { (css_served(&b).as_deref() == Some(STORED_CSS)).then_some(()) },
    )
    .await;
}

/// The fixture's store-owned lineage of [`THEME`] (the [`Image`]'s folder shares its id).
fn store_owned_lineage() -> NewLineage {
    let mut store_owned = lineage(THEME);
    store_owned.origin = Origin::Store;
    store_owned.meta.base_hash = String::new();
    store_owned
}

/// A store-owned theme none of whose revisions loads serves nothing, and a folder of its
/// id stays hidden rather than stand in for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_owned_theme_none_of_whose_revisions_loads_hides_the_folder_of_its_id() {
    let h = Harness::embedded().await;
    h.themes
        .create_lineage(
            &store_owned_lineage(),
            &files_with(&[("theme.toml", &super::loading::manifest_naming("other"))]),
        )
        .await
        .expect("create the store-owned theme");
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let status = a.status().expect("the theme has a lineage");
    assert_eq!((status.live, status.served), (1, None));
    assert!(status.load_error.is_some(), "{status:?}");
    assert!(css_served(&a).is_none(), "the folder stays hidden");
}

/// A new store-owned theme whose live revision's bytes are not stored yet (its writer
/// stores them just after its commit) hides a folder of its id while every instance waits
/// for them, whether the theme arrives on the change feed or is there at boot, and is
/// served once they are stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_store_owned_theme_waiting_for_its_bytes_hides_the_folder_of_its_id() {
    let h = Harness::embedded().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let folder_css = css_served(&a).expect("the folder serves before the theme exists");
    assert_ne!(folder_css, STORED_CSS);

    // The writer stores the bytes where these instances don't read them yet.
    let elsewhere = tempfile::tempdir().expect("the writer's blob dir");
    let writer = StoredThemes::new(
        h.store.clone(),
        Arc::new(LocalFsBlobStore::new(elsewhere.path().join("blobs"))),
    );
    let files = files_with(&[(CSS, STORED_CSS)]);
    writer
        .create_lineage(&store_owned_lineage(), &files)
        .await
        .expect("create the store-owned theme");
    wait_until("the feed's instance hides the folder", || async {
        css_served(&a).is_none().then_some(())
    })
    .await;
    let waiting = a.status().expect("the theme has a lineage");
    assert_eq!(
        (waiting.live, waiting.served, &waiting.load_error),
        (1, None, &None)
    );
    assert!(
        waiting
            .waiting
            .as_deref()
            .is_some_and(|e| e.contains("not here yet")),
        "{waiting:?}"
    );
    let b = Instance::start(&h, &image.path()).await;
    assert!(
        css_served(&b).is_none(),
        "booted while the bytes are missing, the folder stays hidden"
    );

    for (path, entry) in Tree::of_files(&files).iter() {
        h.blobs
            .inner
            .put(
                &blob_key(&entry.sha256),
                files.get(path).expect("the tree's file").to_vec(),
            )
            .await
            .expect("store the bytes late");
    }
    for instance in [&a, &b] {
        wait_until("the theme is served once its bytes are stored", || async {
            (css_served(instance).as_deref() == Some(STORED_CSS)).then_some(())
        })
        .await;
    }
}
