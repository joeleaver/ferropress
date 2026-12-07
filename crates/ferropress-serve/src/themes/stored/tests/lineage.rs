//! A theme's first revision, and reading revisions and files back.

use ferropress_core::value::{FieldMap, Value};

use super::super::{
    At, OBJECTS_PREFIX, RevisionMeta, RevisionQuery, Source, StateChange, StoredThemeError, Tree,
    blob_key,
};
use super::super::{Origin, Result};
use super::*;
use ferropress_core::ports::BlobStore;

pub(super) async fn a_lineage_starts_at_r1_with_every_file_added(h: &Harness) {
    let state = h.start(THEME).await;
    assert_eq!((state.head, state.live, state.rev), (1, 1, 1));
    assert_eq!(state.newest_base, "base-1");
    assert_eq!(state.origin, Origin::Files);
    assert_eq!(
        h.state(THEME).await,
        state,
        "the returned state is what was stored"
    );

    let r1 = h.themes.revision(THEME, 1).await.unwrap();
    assert_eq!((r1.number, r1.parent, r1.source), (1, 0, Source::Deploy));
    let files = theme_files(THEME);
    assert_eq!(r1.tree, Tree::of_files(&files));
    assert_eq!(r1.tree_hash, r1.tree.hash());
    assert_eq!(r1.base_hash, "base-1");
    assert_eq!(r1.changes.added, files.paths().collect::<Vec<_>>());
    assert!(r1.changes.modified.is_empty() && r1.changes.deleted.is_empty());
    assert_eq!(r1.deploy.as_ref().unwrap()["merged"], false);
    assert_eq!(r1.message, "First boot");
    assert!(r1.created_at > 0);

    // Every distinct body stored once: the stylesheet and its copy share one.
    let distinct: std::collections::BTreeSet<&[u8]> =
        files.paths().map(|p| files.get(p).unwrap()).collect();
    assert_eq!(distinct.len(), files.paths().count() - 1);
    let stored = h
        .blobs
        .list_prefix(&ferropress_core::ports::BlobKey(OBJECTS_PREFIX.to_owned()))
        .await
        .unwrap();
    assert_eq!(stored.len(), distinct.len());
    assert_eq!(h.blobs.puts(), distinct.len());
    assert_eq!(h.refs(files.get(CSS).unwrap()).await, Some(1));
    assert!(stored.contains(&blob_key(&r1.tree.get(LOGO).unwrap().sha256)));
}

pub(super) async fn a_second_lineage_for_the_same_theme_is_a_conflict(h: &Harness) {
    let state = h.start(THEME).await;
    let again = h
        .themes
        .create_lineage(&lineage(THEME), &theme_files(THEME))
        .await;
    assert!(
        matches!(again, Err(StoredThemeError::Conflict(_))),
        "{again:?}"
    );
    assert_eq!(h.state(THEME).await, state, "the loser wrote nothing");
    assert_eq!(h.refs(b"body { color: black; }\n").await, Some(1));
}

pub(super) async fn reads_answer_for_every_tree_and_refuse_what_is_missing(h: &Harness) {
    h.start(THEME).await;
    let files = theme_files(THEME);
    assert_eq!(h.themes.files_at(THEME, At::Live).await.unwrap(), files);
    assert_eq!(
        h.themes.files_at(THEME, At::Revision(1)).await.unwrap(),
        files
    );
    let logo = h.themes.read_file(THEME, At::Live, LOGO).await.unwrap();
    assert_eq!((logo.bytes.as_slice(), logo.size), (PNG, PNG.len() as u64));

    fn not_found<T>(r: Result<T>) -> bool {
        matches!(r, Err(StoredThemeError::NotFound(_)))
    }
    assert!(not_found(h.themes.read_file(THEME, At::Draft, CSS).await));
    assert!(not_found(
        h.themes.read_file(THEME, At::Revision(2), CSS).await
    ));
    assert!(not_found(
        h.themes
            .read_file(THEME, At::Live, "assets/css/absent.css")
            .await
    ));
    assert!(not_found(h.themes.read_file("other", At::Live, CSS).await));
    assert!(not_found(h.themes.revision(THEME, 2).await));
    assert_eq!(h.themes.state("other").await.unwrap(), None);
    assert_eq!(h.themes.draft(THEME).await.unwrap(), None);

    h.themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let draft_css = h.themes.read_file(THEME, At::Draft, CSS).await.unwrap();
    assert_eq!(draft_css.bytes, b"a {}");
    let live_css = h.themes.read_file(THEME, At::Live, CSS).await.unwrap();
    assert_eq!(live_css.bytes, files.get(CSS).unwrap());
}

pub(super) async fn the_timeline_pages_newest_first_and_filters_by_source(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("a {}", &h.admin).await;
    h.publish_css("b {}", &h.admin).await;
    h.publish_css("c {}", &h.agent).await;
    let r2 = h.themes.revision(THEME, 2).await.unwrap();
    let state = h.state(THEME).await;
    let mut meta = RevisionMeta::by(&h.admin, Source::Revert, "base-1", "Reverted to r2");
    meta.reverted_to = 2;
    meta.revert_mode = Some(super::super::RevertMode::Exact);
    let r5 = h
        .themes
        .commit_revision(
            &state,
            r2.tree.clone(),
            meta,
            StateChange::default(),
            None,
            &Default::default(),
        )
        .await
        .unwrap();
    assert_eq!((r5.number, r5.parent, r5.reverted_to), (5, 4, 2));
    assert_eq!(r5.changes.modified, vec![CSS.to_owned()]);

    let numbers =
        |revs: Vec<super::super::Revision>| revs.iter().map(|r| r.number).collect::<Vec<_>>();
    let list = |q| h.themes.list_revisions(THEME, q);
    assert_eq!(
        numbers(list(RevisionQuery::default()).await.unwrap()),
        [5, 4, 3, 2, 1]
    );
    let page = RevisionQuery {
        limit: 2,
        ..Default::default()
    };
    assert_eq!(numbers(list(page).await.unwrap()), [5, 4]);
    let older = RevisionQuery {
        before: Some(4),
        ..Default::default()
    };
    assert_eq!(numbers(list(older).await.unwrap()), [3, 2, 1]);
    let reverts = RevisionQuery {
        source: Some(Source::Revert),
        ..Default::default()
    };
    assert_eq!(numbers(list(reverts).await.unwrap()), [5]);
    let mcp = RevisionQuery {
        source: Some(Source::Mcp),
        ..Default::default()
    };
    assert_eq!(numbers(list(mcp).await.unwrap()), [4]);
    assert!(
        h.themes
            .list_revisions("other", RevisionQuery::default())
            .await
            .unwrap()
            .is_empty()
    );
}

pub(super) async fn a_deleted_theme_refuses_writes_but_keeps_its_history(h: &Harness) {
    h.start(THEME).await;
    h.patch_state(
        THEME,
        FieldMap::from([("deleted_at".to_owned(), Value::DateTime(1))]),
    )
    .await;
    let write = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await;
    assert!(
        matches!(write, Err(StoredThemeError::NotFound(_))),
        "{write:?}"
    );
    let history = h
        .themes
        .list_revisions(THEME, RevisionQuery::default())
        .await
        .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(h.state(THEME).await.deleted_at, Some(1));
}
