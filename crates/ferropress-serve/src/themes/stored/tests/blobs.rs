//! Content-addressed blobs and their reference counts (sections 2.2 and 11.8).

use std::time::{Duration, Instant};

use ferropress_core::value::{FieldMap, Value};

use super::super::{OBJECT_TYPE, blob_key, sha256_hex};
use super::*;
use ferropress_core::ports::BlobStore;

pub(super) async fn identical_bytes_are_one_blob_stored_once(h: &Harness) {
    h.start(THEME).await;
    let bodies = h.blobs.puts();
    assert_eq!(
        bodies,
        theme_files(THEME).paths().count() - 1,
        "the copy shares a blob"
    );
    // Another theme with the same files but its own manifest stores one new blob.
    h.start("lean").await;
    assert_eq!(h.blobs.puts(), bodies + 1);
    assert_eq!(h.refs(b"body { color: black; }\n").await, Some(2));
    assert_eq!(h.refs(PNG).await, Some(2));

    // A draft file whose bytes another file already has stores nothing new.
    let base = String::from_utf8(theme_files(THEME).get("base.html").unwrap().to_vec()).unwrap();
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write("single.html", &base)])
        .await
        .unwrap();
    assert_eq!(h.blobs.puts(), bodies + 1);
    let draft = h
        .themes
        .write_files(&h.admin, THEME, draft.version, &[write(CSS, "new {}")])
        .await
        .unwrap();
    assert_eq!(h.blobs.puts(), bodies + 2);
    h.themes
        .write_files(&h.admin, THEME, draft.version, &[write(CSS, "new {}")])
        .await
        .unwrap();
    assert_eq!(
        h.blobs.puts(),
        bodies + 2,
        "storing an existing blob is a no-op"
    );
    assert!(
        h.blobs
            .exists(&blob_key(&sha256_hex(b"new {}")))
            .await
            .unwrap()
    );
}

pub(super) async fn reference_counts_follow_drafts_and_revisions(h: &Harness) {
    h.start(THEME).await;
    let old = b"body { color: black; }\n".as_slice();
    assert_eq!(h.refs(old).await, Some(1), "r1 names it once, at two paths");

    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    assert_eq!(
        (h.refs(old).await, h.refs(b"a {}").await),
        (Some(2), Some(1))
    );
    h.themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await
        .unwrap();
    assert_eq!(
        (h.refs(old).await, h.refs(b"a {}").await),
        (Some(2), Some(1)),
        "r1 + r2; r2"
    );

    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write("assets/css/copy.css", "a {}")])
        .await
        .unwrap();
    assert_eq!(
        (h.refs(old).await, h.refs(b"a {}").await),
        (Some(2), Some(2)),
        "r1 + r2; r2 + draft"
    );
    h.themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await
        .unwrap();
    assert_eq!(
        (h.refs(old).await, h.refs(b"a {}").await),
        (Some(2), Some(2)),
        "r1 + r2; r2 + r3"
    );
}

pub(super) async fn a_writer_waits_out_a_sweep_and_recreates_the_row(h: &Harness) {
    h.start(THEME).await;
    let body = "swept {}";
    // The sweep has marked this blob's row `deleting` (refs 0) and is about to remove it.
    let row = h
        .store
        .create(
            &OBJECT_TYPE.into(),
            FieldMap::from([
                (
                    "sha256".to_owned(),
                    Value::String(sha256_hex(body.as_bytes())),
                ),
                ("refs".to_owned(), Value::U64(0)),
                ("deleting".to_owned(), Value::Bool(true)),
            ]),
        )
        .await
        .unwrap();
    let store = h.store.clone();
    let sweep = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        store.delete(&OBJECT_TYPE.into(), row).await.unwrap();
    });
    let started = Instant::now();
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, body)])
        .await
        .unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "the writer waited for the sweep"
    );
    sweep.await.unwrap();
    assert_eq!(draft.version, 1);
    let object = super::super::blobs::find_object(h.store.as_ref(), &sha256_hex(body.as_bytes()))
        .await
        .unwrap()
        .expect("a new row");
    assert_ne!(object.id, row);
    assert_eq!((object.refs, object.deleting), (1, false));
    assert!(
        h.blobs.exists(&blob_key(&object.sha256)).await.unwrap(),
        "bytes written after"
    );
}
