//! A deleted store-owned theme (history, section 11.6): every instance stops serving it once
//! the delete reaches it on the change feed, a folder that shares its id stays hidden rather
//! than stand in for it, and a restore serves its live revision again.

use super::*;
use crate::themes::stored::tests::{CSS, lineage};
use crate::themes::stored::{LocalThemes, Origin};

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
