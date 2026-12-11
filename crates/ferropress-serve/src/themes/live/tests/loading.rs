//! A live revision that does not load: one whose bytes are not stored yet is picked up once
//! they are; one this binary refuses is replaced by the newest earlier revision that loads,
//! or failing that the folder.

use super::*;
use crate::themes::stored::blob_key;
use crate::themes::stored::tests::{CSS, lineage};
use ferropress_core::ports::BlobStore;

/// The fixture's manifest naming theme `id` instead: a tree that loads, but as another
/// theme, so serving it as [`THEME`] is refused.
pub(super) fn manifest_naming(id: &str) -> Vec<u8> {
    let manifest = String::from_utf8(
        theme_files(THEME)
            .get("theme.toml")
            .expect("a manifest")
            .to_vec(),
    )
    .expect("a UTF-8 manifest");
    let line = format!("id = \"{THEME}\"\n");
    assert!(manifest.contains(&line));
    manifest
        .replacen(&line, &format!("id = \"{id}\"\n"), 1)
        .into_bytes()
}

/// A writer stores a revision's bytes after its commit (section 11.8). An instance that sees
/// the commit first keeps serving what it served, and serves the revision once the bytes
/// arrive, without another change to the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revision_whose_bytes_arrive_after_its_commit_is_served_once_they_do() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;

    let css = b"body { color: green; }\n";
    let files = files_with(&[(CSS, css)]);
    let sha = Tree::of_files(&files)
        .iter()
        .find(|(path, _)| *path == CSS)
        .map(|(_, e)| e.sha256.clone())
        .expect("the stylesheet's entry");
    commit_tree(&h, &files, &[&sha]).await;

    // However the feed and this refresh interleave, r2 cannot load yet: r1 stays served.
    a.live.refresh(THEME).await.expect("refresh");
    assert_eq!(
        a.status().map(|s| (s.live, s.served, s.load_error)),
        Some((1, Some(1), None))
    );
    a.html(&h, "/").await;

    h.blobs
        .inner
        .put(&blob_key(&sha), css.to_vec())
        .await
        .expect("store the bytes late");
    let status = a.wait_serving(2, Some(2)).await;
    assert_eq!((status.fallback, status.load_error), (Some(1), None));
    let version = css_version(&a.html(&h, "/").await);
    assert_eq!(css_at(&a, &version), (css.to_vec(), true));
}

/// A live revision this binary refuses is replaced by the newest earlier one that loads,
/// and the status says why; the next good revision is served again (with no fallback, as
/// its parent does not load).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_revision_that_does_not_load_serves_the_newest_earlier_one() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let r1_home = a.html(&h, "/").await;

    commit_tree(
        &h,
        &files_with(&[("theme.toml", &manifest_naming("other"))]),
        &[],
    )
    .await;
    let status = a.wait_serving(2, Some(1)).await;
    assert_eq!(status.fallback, None);
    let error = status.load_error.expect("the status says why");
    assert!(
        error.starts_with("r2: ") && error.contains("\"other\""),
        "{error}"
    );
    assert_eq!(a.html(&h, "/").await, r1_home);

    commit_tree(&h, &files_with(&[(CSS, b"body { color: blue; }\n")]), &[]).await;
    let status = a.wait_serving(3, Some(3)).await;
    assert_eq!((status.fallback, status.load_error), (None, None));
    let no_fallback = status
        .fallback_error
        .expect("the status says why r3 has no fallback");
    assert!(
        no_fallback.starts_with("r2: ") && no_fallback.contains("\"other\""),
        "{no_fallback}"
    );
}

/// A live revision the server fails to smoke-render (here every render stalls: a zero
/// wall-clock limit) failed on the host's account, not its own: it is not replaced by an
/// earlier revision with a load error. The instance keeps serving what it served, and serves
/// the revision once the host recovers, without another change to the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_revision_the_host_stalls_is_tried_again_not_refused() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let r1_home = a.html(&h, "/").await;

    a.live.set_load_limits(ferropress_theme::SandboxLimits {
        render_wall_time: Duration::ZERO,
        ..ferropress_theme::SandboxLimits::default()
    });
    commit_tree(&h, &files_with(&[(CSS, b"body { color: teal; }\n")]), &[]).await;
    // However the feed and this refresh interleave, r2 cannot be checked yet: r1 stays
    // served, with no load error charged to r2.
    a.live.refresh(THEME).await.expect("refresh");
    assert_eq!(
        a.status().map(|s| (s.live, s.served, s.load_error)),
        Some((1, Some(1), None))
    );
    assert_eq!(a.html(&h, "/").await, r1_home);

    a.live
        .set_load_limits(ferropress_theme::SandboxLimits::default());
    let status = a.wait_serving(2, Some(2)).await;
    assert_eq!((status.fallback, status.load_error), (Some(1), None));
    assert_ne!(a.html(&h, "/").await, r1_home);
}

/// Even once the retries are spent, a revision the server cannot check is never decided on:
/// the instance keeps serving what it serves, rather than searching for an earlier revision
/// (which the stalled host cannot check either) and dropping a healthy one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revision_the_host_keeps_stalling_is_not_given_up_on() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    a.wait_serving(2, Some(2)).await;
    let r2_home = a.html(&h, "/").await;

    a.live.set_load_limits(ferropress_theme::SandboxLimits {
        render_wall_time: Duration::ZERO,
        ..ferropress_theme::SandboxLimits::default()
    });
    commit_tree(&h, &files_with(&[(CSS, b"body { color: teal; }\n")]), &[]).await;
    // The last of the retries, which gives up on a revision that is only missing its bytes.
    a.live
        .refresh_attempt(THEME, Some(super::super::retry::LOAD_RETRIES.len() - 1))
        .await
        .expect("refresh");
    let status = a.status().expect("a lineage");
    assert_eq!(
        (status.live, status.served, status.load_error),
        (2, Some(2), None),
        "r2 stays served as it was"
    );
    assert_eq!(a.html(&h, "/").await, r2_home);
}

/// A live revision that does not load for a reason of its own sends the instance looking
/// for an earlier one; an earlier revision the server cannot check stops that search (the
/// instance keeps serving what it serves), rather than being skipped for an older one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_search_for_an_earlier_revision_stops_at_one_the_host_stalls() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    a.wait_serving(2, Some(2)).await;
    let r2_home = a.html(&h, "/").await;

    a.live.set_load_limits(ferropress_theme::SandboxLimits {
        render_wall_time: Duration::ZERO,
        ..ferropress_theme::SandboxLimits::default()
    });
    // r3 fails to compile, before any smoke render: refused on its own account.
    commit_tree(&h, &files_with(&[("single.html", b"{% if %}\n")]), &[]).await;
    a.live.refresh(THEME).await.expect("refresh");
    let status = a.status().expect("a lineage");
    assert_eq!(
        (status.live, status.served, status.load_error),
        (2, Some(2), None),
        "r2, which the stalled host cannot check, is neither skipped nor replaced by r1"
    );
    assert_eq!(a.html(&h, "/").await, r2_home);
}

/// When no stored revision loads, the theme's folder is served, as with no lineage at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lineage_none_of_whose_revisions_load_serves_the_folder() {
    let image = Image::new();
    let plain = Harness::embedded().await;
    select_theme(&plain.store).await;
    let folder = Instance::start(&plain, &image.path()).await;

    let h = Harness::embedded().await;
    select_theme(&h.store).await;
    h.themes
        .create_lineage(
            &lineage(THEME),
            &files_with(&[("theme.toml", &manifest_naming("other"))]),
        )
        .await
        .expect("create the lineage");
    let a = Instance::start(&h, &image.path()).await;
    let status = a.status().expect("a lineage");
    assert_eq!(
        (status.live, status.served, status.fallback),
        (1, None, None)
    );
    assert!(status.load_error.is_some());
    assert_eq!(a.html(&h, "/").await, folder.html(&plain, "/").await);
}

/// A state row this binary cannot read (an origin a newer binary introduced) neither stops
/// boot nor the regen loop. An instance serving the theme keeps serving its published
/// revision, through a single refresh and a refresh of every theme alike; an instance that
/// boots with nothing served for it serves its folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreadable_state_row_stops_nothing() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let folder_home = a.html(&h, "/").await;
    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    a.wait_serving(2, Some(2)).await;
    let published = a.html(&h, "/").await;
    assert_ne!(published, folder_home);

    let alien = ferropress_core::value::FieldMap::from([(
        "origin".to_owned(),
        ferropress_core::value::Value::String("alien".to_owned()),
    )]);
    h.patch_state(THEME, alien).await;
    a.live
        .refresh(THEME)
        .await
        .expect("an unreadable row is not an error");
    assert_eq!(a.html(&h, "/").await, published);
    a.live.refresh_all().await.expect("nor for every theme");
    assert_eq!(
        a.html(&h, "/").await,
        published,
        "still the published revision"
    );
    assert_eq!(a.status().map(|s| (s.live, s.served)), Some((2, Some(2))));

    let b = Instance::start(&h, &image.path()).await;
    assert_eq!(
        b.status(),
        None,
        "the unreadable lineage is skipped at boot"
    );
    assert_eq!(b.html(&h, "/").await, folder_home, "its folder is served");
}
