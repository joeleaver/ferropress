//! Concurrent writers (section 11.3): numbers stay dense, one winner per race, and a race
//! on a shared blob's reference count is not the caller's conflict.

use std::collections::BTreeMap;

use super::super::{RevisionMeta, Source, StateChange, StoredThemeError, StoredThemes};
use super::*;

/// Commit `tree`-of-r1 revisions until the theme's head is `head`.
async fn advance_to(h: &Harness, head: u64) {
    let r1 = h.themes.revision(THEME, 1).await.unwrap();
    while h.state(THEME).await.head < head {
        let state = h.state(THEME).await;
        let meta = RevisionMeta::system(Source::Deploy, "base-1", "");
        h.themes
            .commit_revision(
                &state,
                r1.tree.clone(),
                meta,
                StateChange::default(),
                None,
                &BTreeMap::new(),
            )
            .await
            .unwrap();
    }
}

/// The theme's revision numbers, oldest first, each checked to have the one before it as
/// its parent.
async fn dense_numbers(h: &Harness) -> Vec<u64> {
    let query = super::super::RevisionQuery {
        limit: usize::MAX,
        ..Default::default()
    };
    let mut revisions = h.themes.list_revisions(THEME, query).await.unwrap();
    revisions.reverse();
    for r in &revisions {
        assert_eq!(
            r.parent,
            r.number - 1,
            "r{} has parent r{}",
            r.number,
            r.parent
        );
    }
    revisions.iter().map(|r| r.number).collect()
}

pub(super) async fn two_publishes_racing_get_r37_and_a_conflict(h: &Harness) {
    h.start(THEME).await;
    advance_to(h, 36).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let (ada, bot) = (h.admin.clone(), h.agent.clone());
    let (a, b) = tokio::join!(
        h.themes.publish(&ada, THEME, draft.version, "a", &h.site),
        h.themes.publish(&bot, THEME, draft.version, "b", &h.site),
    );
    let (won, lost) = match (a, b) {
        (Ok(won), Err(lost)) | (Err(lost), Ok(won)) => (won, lost),
        other => panic!("expected one winner and one conflict, got {other:?}"),
    };
    assert_eq!((won.revision.number, won.revision.parent), (37, 36));
    assert!(matches!(lost, StoredThemeError::Conflict(_)), "{lost:?}");
    assert_eq!(dense_numbers(h).await, (1..=37).collect::<Vec<_>>());
    let state = h.state(THEME).await;
    assert_eq!((state.head, state.live), (37, 37));

    // A publish racing a deploy's revision: again one r38 and one conflict.
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "b {}")])
        .await
        .unwrap();
    let state = h.state(THEME).await;
    let r1 = h.themes.revision(THEME, 1).await.unwrap();
    let deploy = RevisionMeta::system(Source::Deploy, "base-1", "deploy");
    let (ada, no_bytes) = (h.admin.clone(), BTreeMap::new());
    let (publish, commit) = tokio::join!(
        h.themes.publish(&ada, THEME, draft.version, "b", &h.site),
        h.themes.commit_revision(
            &state,
            r1.tree,
            deploy,
            StateChange::default(),
            None,
            &no_bytes
        ),
    );
    let numbers: Vec<u64> = [
        publish.as_ref().ok().map(|p| p.revision.number),
        commit.as_ref().ok().map(|r| r.number),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert_eq!(
        numbers,
        [38],
        "exactly one of them made r38: {publish:?} / {commit:?}"
    );
    assert_eq!(dense_numbers(h).await, (1..=38).collect::<Vec<_>>());

    // The unique key is the second guard: even a write that skipped the `rev` guard could
    // not create a second r37.
    let mut dup = h.themes.revision(THEME, 37).await.unwrap().fields();
    dup.insert(
        "message".into(),
        ferropress_core::value::Value::String("dup".into()),
    );
    let again = h.store.create(&"ThemeRevision".into(), dup).await;
    assert!(
        matches!(
            again,
            Err(ferropress_core::error::CoreError::UniqueViolation { .. })
        ),
        "{again:?}"
    );
}

pub(super) async fn two_revision_commits_racing_leave_no_gap_and_no_duplicate(h: &Harness) {
    h.start(THEME).await;
    let writers = 6;
    let tasks: Vec<_> = (0..writers)
        .map(|i| {
            let themes: StoredThemes = h.themes.clone();
            tokio::spawn(async move {
                let r1 = themes.revision(THEME, 1).await.unwrap();
                let mut conflicts = 0;
                loop {
                    let state = themes.state(THEME).await.unwrap().unwrap();
                    let meta =
                        RevisionMeta::system(Source::Deploy, "base-1", &format!("writer {i}"));
                    match themes
                        .commit_revision(
                            &state,
                            r1.tree.clone(),
                            meta,
                            StateChange::default(),
                            None,
                            &BTreeMap::new(),
                        )
                        .await
                    {
                        Ok(r) => return (r.number, conflicts),
                        Err(StoredThemeError::Conflict(_)) => conflicts += 1,
                        Err(e) => panic!("writer {i}: {e}"),
                    }
                }
            })
        })
        .collect();
    let mut numbers = Vec::new();
    for task in tasks {
        numbers.push(task.await.unwrap().0);
    }
    numbers.sort_unstable();
    assert_eq!(
        numbers,
        (2..=writers + 1).collect::<Vec<_>>(),
        "each writer got its own number"
    );
    assert_eq!(
        dense_numbers(h).await,
        (1..=writers + 1).collect::<Vec<_>>()
    );
    assert_eq!(h.state(THEME).await.rev, writers + 1);
}

pub(super) async fn two_draft_starts_racing_get_one_draft(h: &Harness) {
    h.start(THEME).await;
    let (wa, wb) = ([write(CSS, "a {}")], [write(CSS, "b {}")]);
    let (a, b) = tokio::join!(
        h.themes.write_files(&h.admin, THEME, 0, &wa),
        h.themes.write_files(&h.admin, THEME, 0, &wb),
    );
    let (won, lost, lost_css) = match (a, b) {
        (Ok(w), Err(l)) => (w, l, "b {}"),
        (Err(l), Ok(w)) => (w, l, "a {}"),
        other => panic!("expected one draft and one conflict, got {other:?}"),
    };
    assert!(matches!(lost, StoredThemeError::Conflict(_)), "{lost:?}");
    assert_eq!(h.themes.draft(THEME).await.unwrap(), Some(won));
    assert_eq!(
        h.refs(lost_css.as_bytes()).await,
        None,
        "the loser counted no reference"
    );
}

pub(super) async fn drafts_sharing_a_new_blob_both_land(h: &Harness) {
    h.start(THEME).await;
    h.start("lean").await;
    let shared = "shared { margin: 0; }";
    for round in 0..3u64 {
        let content = format!("{shared} /* {round} */");
        let change = [write(CSS, &content)];
        let (a, b) = tokio::join!(
            h.themes.write_files(&h.admin, THEME, round, &change),
            h.themes.write_files(&h.admin, "lean", round, &change),
        );
        assert_eq!(
            a.unwrap().version,
            round + 1,
            "no conflict surfaces for a shared blob"
        );
        assert_eq!(b.unwrap().version, round + 1);
        assert_eq!(h.refs(content.as_bytes()).await, Some(2), "round {round}");
    }
}
