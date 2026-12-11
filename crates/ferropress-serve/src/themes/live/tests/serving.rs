//! Every instance serves the live revision: a publish and a revert reach an instance that
//! did not make them, assets come from the stored tree, and an unedited file theme is served
//! from its folder exactly as before.

use serde_json::json;

use ferropress_core::value::{FieldMap, Value};

use super::*;
use crate::themes::stored::tests::{CSS, START_CSS};

/// A publish through the service reaches both instances through the change feed, with no
/// restart: each serves the new revision's stylesheet, under a new asset version that is
/// current, and keeps r1 as the fallback.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_publish_is_served_by_every_instance_without_a_restart() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let b = Instance::start(&h, &image.path()).await;
    let before = b.html(&h, "/").await;
    assert_eq!(b.status().map(|s| (s.live, s.served)), Some((1, Some(1))));

    let r2 = publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    assert_eq!(r2.number, 2);

    for instance in [&a, &b] {
        let status = instance.wait_serving(2, Some(2)).await;
        assert_eq!(status.fallback, Some(1), "r2's parent is its fallback");
        assert_eq!(status.load_error, None);
        let html = instance.html(&h, "/").await;
        let version = css_version(&html);
        assert_ne!(version, css_version(&before), "new assets, new version");
        assert_eq!(
            css_at(instance, &version),
            (b"body { color: red; }\n".to_vec(), true),
            "the stylesheet comes from the stored revision"
        );
    }
}

/// A revert is a revision like any other: every instance serves it, and the page is the one
/// r1 served, byte for byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revert_is_served() {
    let h = started().await;
    let image = Image::new();
    let b = Instance::start(&h, &image.path()).await;
    let original = b.html(&h, "/").await;

    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    b.wait_serving(2, Some(2)).await;
    assert_ne!(b.html(&h, "/").await, original);

    // A revert to r1 through the draft (section 11.4).
    let start = String::from_utf8(START_CSS.to_vec()).expect("UTF-8 CSS");
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, &start)])
        .await
        .expect("write the revert");
    h.patch_draft(
        THEME,
        FieldMap::from([(
            "revert".to_owned(),
            Value::Json(json!({ "to": 1, "mode": "exact" })),
        )]),
    )
    .await;
    let r3 = h
        .themes
        .publish(&h.admin, THEME, draft.version, "", &h.site)
        .await
        .expect("publish the revert")
        .revision;
    assert_eq!((r3.number, r3.source), (3, Source::Revert));

    let status = b.wait_serving(3, Some(3)).await;
    assert_eq!(
        status.fallback,
        Some(2),
        "a revert's parent is the revision reverted from"
    );
    assert_eq!(b.html(&h, "/").await, original);
    let (css, current) = css_at(&b, &css_version(&original));
    assert_eq!((css.as_slice(), current), (START_CSS, true));
}

/// A file theme nobody edited (its live revision is its folder's tree) is served from the
/// folder's sources: no blob is read, and every page, the not-found page and every asset are
/// byte-identical to an instance whose store has no lineage for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unedited_file_theme_serves_from_its_folder_byte_identical() {
    let image = Image::new();

    let plain = Harness::embedded().await;
    select_theme(&plain.store).await;
    let without = Instance::start(&plain, &image.path()).await;
    assert_eq!(
        without.status(),
        None,
        "no lineage, nothing stored to serve"
    );

    let h = started().await;
    let reads = h.blobs.gets();
    let with = Instance::start(&h, &image.path()).await;
    assert_eq!(
        with.status(),
        Some(LiveStatus {
            live: 1,
            served: Some(1),
            fallback: None,
            fallback_error: None,
            load_error: None,
            waiting: None,
        })
    );
    assert_eq!(
        h.blobs.gets(),
        reads,
        "serving the folder's tree reads no blob"
    );

    let home = with.html(&h, "/").await;
    assert_eq!(home, without.html(&plain, "/").await);
    assert_eq!(
        with.not_found(&h, "/nowhere").await,
        without.not_found(&plain, "/nowhere").await
    );
    let version = css_version(&home);
    for path in [CSS_ASSET, "img/logo.png", "img/mark.svg"] {
        let served = with.handle.asset_for(THEME, &version, path).expect("asset");
        let folder = without
            .handle
            .asset_for(THEME, &version, path)
            .expect("asset");
        assert_eq!(
            (served.asset.bytes, served.asset.etag, served.current),
            (folder.asset.bytes, folder.asset.etag, folder.current),
            "{path}"
        );
    }
}

/// A theme's assets come from the stored tree: a file the folder does not have is served,
/// with its content type, and a stale version gets the live bytes, not marked current.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn assets_come_from_the_stored_tree() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    assert!(
        a.handle.asset_for(THEME, "any", "css/extra.css").is_none(),
        "the folder has no extra.css"
    );
    let old_version = css_version(&a.html(&h, "/").await);

    publish(
        &h,
        &[("assets/css/extra.css", "p { margin: 0; }\n")],
        "Extra",
    )
    .await;
    a.wait_serving(2, Some(2)).await;

    let version = css_version(&a.html(&h, "/").await);
    let extra = a
        .handle
        .asset_for(THEME, &version, "css/extra.css")
        .expect("the stored tree's new file is served");
    assert_eq!(extra.asset.bytes.as_ref(), b"p { margin: 0; }\n");
    assert!(extra.asset.content_type.starts_with("text/css"));
    assert!(extra.current);

    // r1's version is r2's fallback's, so it is still current (a page the fallback renders
    // links it); a version no revision has gets the live file, revalidated.
    assert_eq!(css_at(&a, &old_version), (START_CSS.to_vec(), true));
    let stale = a
        .handle
        .asset_for(THEME, "0000stale", "css/extra.css")
        .expect("the live file under a stale version");
    assert_eq!(
        (stale.asset.bytes.as_ref(), stale.current),
        (&b"p { margin: 0; }\n"[..], false)
    );
}
