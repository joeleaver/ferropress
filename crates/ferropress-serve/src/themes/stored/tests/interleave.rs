//! A competing write landing between the service's read and its commit. Each case holds
//! the service's transaction, writes directly to the store, then lets the commit run:
//! the guard on what was read must refuse it (or, for reference counts, retry it).

use ferropress_core::value::{FieldMap, Value};

use super::super::{At, FileChange, StoredThemeError};
use super::*;

fn is_conflict<T: std::fmt::Debug>(r: &super::super::Result<T>) -> bool {
    matches!(r, Err(StoredThemeError::Conflict(_)))
}

pub(super) async fn a_publish_whose_state_moved_before_commit_is_refused(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let ada = h.admin.clone();
    let mut held = h.interposer.hold_next_transaction();
    let (published, ()) = tokio::join!(
        h.themes.publish(&ada, THEME, draft.version, "m", &h.site),
        async {
            held.reached().await;
            // The theme is deleted while the publish is in flight.
            h.patch_state(
                THEME,
                FieldMap::from([("deleted_at".to_owned(), Value::DateTime(5))]),
            )
            .await;
            held.resume();
        }
    );
    assert!(is_conflict(&published), "{published:?}");
    let state = h.state(THEME).await;
    assert_eq!((state.head, state.live, state.deleted_at), (1, 1, Some(5)));
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        Some(draft),
        "the draft is kept"
    );
}

pub(super) async fn a_publish_whose_draft_moved_before_commit_is_refused(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let ada = h.admin.clone();
    let direct = h.direct();
    let mut held = h.interposer.hold_next_transaction();
    let (published, ()) = tokio::join!(
        h.themes.publish(&ada, THEME, draft.version, "m", &h.site),
        async {
            held.reached().await;
            direct
                .write_files(&h.admin, THEME, draft.version, &[write(CSS, "b {}")])
                .await
                .unwrap();
            held.resume();
        }
    );
    assert!(is_conflict(&published), "{published:?}");
    assert_eq!(
        h.state(THEME).await.head,
        1,
        "the older tree was not published"
    );
    let kept = h
        .themes
        .draft(THEME)
        .await
        .unwrap()
        .expect("the newer draft survives");
    assert_eq!(kept.version, draft.version + 1);
    assert_eq!(h.refs(b"b {}").await, Some(1));
    assert_eq!(
        h.refs(b"a {}").await,
        Some(0),
        "its row waits for the sweep"
    );
}

pub(super) async fn a_write_whose_draft_moved_before_commit_is_refused(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let direct = h.direct();
    let change = [write("base.html", "lost?")];
    let mut held = h.interposer.hold_next_transaction();
    let (written, ()) = tokio::join!(
        h.themes
            .write_files(&h.admin, THEME, draft.version, &change),
        async {
            held.reached().await;
            direct
                .write_files(&h.admin, THEME, draft.version, &[write(CSS, "b {}")])
                .await
                .unwrap();
            held.resume();
        }
    );
    assert!(is_conflict(&written), "{written:?}");
    let kept = h.themes.draft(THEME).await.unwrap().unwrap();
    assert_eq!(kept.version, draft.version + 1);
    assert_eq!(
        kept.tree.get(CSS),
        Some(&super::super::TreeEntry::of(b"b {}")),
        "not overwritten"
    );
    assert_eq!(h.refs(b"lost?").await, None);
}

pub(super) async fn a_discard_whose_draft_moved_before_commit_is_refused(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let direct = h.direct();
    let mut held = h.interposer.hold_next_transaction();
    let (discarded, ()) = tokio::join!(
        h.themes.discard_draft(&h.admin, THEME, draft.version),
        async {
            held.reached().await;
            // A new file with new bytes: no blob the discard counts down moves, so only the
            // draft's version can tell the discard it read an older draft.
            direct
                .write_files(
                    &h.admin,
                    THEME,
                    draft.version,
                    &[write("assets/css/new.css", "n {}")],
                )
                .await
                .unwrap();
            held.resume();
        }
    );
    assert!(is_conflict(&discarded), "{discarded:?}");
    let kept = h
        .themes
        .draft(THEME)
        .await
        .unwrap()
        .expect("the newer draft survives");
    assert_eq!(kept.version, draft.version + 1);
    assert_eq!(h.refs(b"n {}").await, Some(1));
}

pub(super) async fn taking_over_an_opened_row_that_was_brought_up_to_date_rereads_it(h: &Harness) {
    h.start(THEME).await;
    h.leave_an_opened_row().await;
    let direct = h.direct();
    let change = [write(CSS, "x {}")];
    let mut held = h.interposer.hold_next_transaction();
    let (written, ()) = tokio::join!(h.themes.write_files(&h.admin, THEME, 0, &change), async {
        held.reached().await;
        // Live moves on, and another first write brings the opened row up to date, then
        // fails on its own change: the row is still at version 0, with a new tree.
        h.deploy_new_toml(&direct).await;
        let missing = [FileChange::Delete {
            path: "assets/css/absent.css".into(),
        }];
        assert!(
            direct
                .write_files(&h.admin, THEME, 0, &missing)
                .await
                .is_err()
        );
        held.resume();
    });
    let draft = written.unwrap();
    assert_eq!(
        (draft.version, draft.from_revision),
        (1, 2),
        "written onto the fresh row"
    );
    let file = |at| h.themes.read_file(THEME, at, "theme.toml");
    let (r1_toml, new_toml) = (
        file(At::Revision(1)).await.unwrap().bytes,
        file(At::Live).await.unwrap().bytes,
    );
    assert_eq!(file(At::Draft).await.unwrap().bytes, new_toml);
    assert_eq!(
        h.refs(&r1_toml).await,
        Some(1),
        "only r1 names its theme.toml"
    );
    assert_eq!(
        h.refs(&new_toml).await,
        Some(2),
        "r2 and the draft name the new one"
    );
}

pub(super) async fn a_reference_count_that_moved_before_commit_is_recounted(h: &Harness) {
    h.start(THEME).await;
    h.start("lean").await;
    h.start("third").await;
    let content = "shared {}";
    let change = [write(CSS, content)];
    // The blob's row exists first, so both writers update its count (rather than one
    // losing the race to create it).
    h.themes
        .write_files(&h.admin, "third", 0, &change)
        .await
        .unwrap();
    let direct = h.direct();
    // A first write opens its draft row, then writes: hold the write.
    let mut held = h.interposer.hold_transaction_after(1);
    let (written, ()) = tokio::join!(h.themes.write_files(&h.admin, THEME, 0, &change), async {
        held.reached().await;
        direct
            .write_files(&h.admin, "lean", 0, &change)
            .await
            .unwrap();
        held.resume();
    });
    written.unwrap();
    assert_eq!(
        h.refs(content.as_bytes()).await,
        Some(3),
        "no increment is lost"
    );
}
