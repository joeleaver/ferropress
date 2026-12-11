//! Loads are serialized per theme, and only per theme: while one theme's load runs (a retry
//! the host stalls holds it for half a minute at a time), every other theme's refresh, alone
//! or in a refresh of every theme, goes ahead; the theme's own refresh waits for its turn and
//! then reads its state afresh.

use super::*;
use crate::themes::stored::tests::CSS;

/// A second file theme of the harness's store, which the [`Image`] has no folder for: it
/// serves from its stored revisions alone.
const OTHER: &str = "plain";

/// A [`LiveThemes`] over the harness's store and the image's folders, with no regen loop: only
/// the test's own calls load anything.
fn bare(h: &Harness, image: &Image) -> LiveThemes {
    let handle =
        ThemeHandle::new(ThemeRegistry::load_dir(&image.path()), THEME).expect("the theme builds");
    LiveThemes::new(StoredThemes::new(h.store.clone(), h.blobs.clone()), handle)
}

/// The live and served revisions `live` serves for `theme`.
fn serving(live: &LiveThemes, theme: &str) -> Option<(u64, Option<u64>)> {
    live.handle()
        .live_status(theme)
        .map(|status| (status.live, status.served))
}

/// Publish, through the service's real path, a stylesheet of `color` for `theme`.
async fn publish_to(h: &Harness, theme: &str, color: &str) {
    let css = format!("body {{ color: {color}; }}\n");
    let draft = h
        .themes
        .write_files(&h.admin, theme, 0, &[write(CSS, &css)])
        .await
        .expect("write the draft");
    h.themes
        .publish(&h.admin, theme, draft.version, color, &h.site)
        .await
        .expect("publish");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_theme_being_loaded_holds_up_no_other_themes_refresh() {
    let h = started().await;
    h.start(OTHER).await;
    let image = Image::new();
    let live = bare(&h, &image);
    live.refresh_all().await.expect("serve every theme");
    assert_eq!(serving(&live, THEME), Some((1, Some(1))));
    assert_eq!(serving(&live, OTHER), Some((1, Some(1))));

    // A load of THEME that does not end until the test says so.
    let stalled = live.locks.lock(THEME).await;

    publish_to(&h, OTHER, "red").await;
    tokio::time::timeout(WAIT, live.refresh(OTHER))
        .await
        .expect("another theme's refresh is not held up")
        .expect("refresh");
    assert_eq!(serving(&live, OTHER), Some((2, Some(2))));

    // A refresh of every theme serves the others at once, and THEME once its load ends.
    publish_to(&h, OTHER, "teal").await;
    publish_to(&h, THEME, "navy").await;
    let all = tokio::spawn({
        let live = live.clone();
        async move { live.refresh_all().await }
    });
    wait_until("the refresh of every theme serves OTHER's r3", || async {
        (serving(&live, OTHER) == Some((3, Some(3)))).then_some(())
    })
    .await;
    // THEME's own refresh waits for the load that holds it.
    let own = tokio::spawn({
        let live = live.clone();
        async move { live.refresh(THEME).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!all.is_finished(), "THEME is still to be refreshed");
    assert!(!own.is_finished(), "THEME's refresh waits for its load");
    assert_eq!(serving(&live, THEME), Some((1, Some(1))));

    drop(stalled);
    tokio::time::timeout(WAIT, all)
        .await
        .expect("the refresh of every theme ends")
        .expect("the task runs")
        .expect("refresh every theme");
    tokio::time::timeout(WAIT, own)
        .await
        .expect("THEME's refresh ends")
        .expect("the task runs")
        .expect("refresh THEME");
    assert_eq!(serving(&live, THEME), Some((2, Some(2))));
    assert_eq!(serving(&live, OTHER), Some((3, Some(3))));
}
