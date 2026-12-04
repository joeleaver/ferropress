//! The audit trail the service writes (`ferropress_core::theme_audit`): every draft write,
//! discard and publish stores its `ThemeChange` row in its own transaction, and a publish
//! ties its draft's rows to the revision it makes.

use ferropress_core::theme_audit::{self, ThemeAction, ThemeChangeRow};

use std::collections::BTreeMap;

use super::super::{At, FileChange, Problem, RevisionMeta, Severity, Source, StoredThemeError};
use super::*;

async fn trail(h: &Harness) -> Vec<ThemeChangeRow> {
    theme_audit::list(h.store.as_ref(), THEME).await.unwrap()
}

fn summary(rows: &[ThemeChangeRow]) -> Vec<(Option<ThemeAction>, Vec<String>, u64)> {
    rows.iter()
        .map(|r| (r.action, r.paths.clone(), r.revision))
        .collect()
}

pub(super) async fn every_change_is_audited_and_publish_ties_its_draft(h: &Harness) {
    h.start(THEME).await;
    assert!(trail(h).await.is_empty(), "a deploy's r1 has no author");
    let user = h.admin.actor().user;

    let d1 = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let d2 = h
        .themes
        .write_files(
            &h.agent,
            THEME,
            d1.version,
            &[
                write("404.html", "gone"),
                FileChange::Delete {
                    path: "assets/css/copy.css".into(),
                },
            ],
        )
        .await
        .unwrap();
    let rows = trail(h).await;
    assert_eq!(
        summary(&rows),
        [
            (Some(ThemeAction::Write), vec![CSS.to_owned()], 0),
            (Some(ThemeAction::Write), vec!["404.html".to_owned()], 0),
            (
                Some(ThemeAction::Delete),
                vec!["assets/css/copy.css".to_owned()],
                0
            ),
        ]
    );
    assert!(
        rows.iter()
            .all(|r| r.draft == d2.id.0 && r.author == Some(user))
    );
    assert_eq!(rows[0].via_token, None, "the session names no token");
    assert_eq!(rows[1].via_token.as_ref().map(|t| t.id.0), Some(TOKEN_ID));

    let r2 = h
        .themes
        .publish(&h.admin, THEME, d2.version, "m")
        .await
        .unwrap()
        .revision;
    let rows = trail(h).await;
    assert_eq!(rows.len(), 4);
    assert!(
        rows[..3].iter().all(|r| r.revision == 2),
        "the draft's rows are tied to r2"
    );
    let publish = &rows[3];
    assert_eq!(publish.action, Some(ThemeAction::Publish));
    assert_eq!((publish.revision, publish.draft), (2, 0));
    assert_eq!(publish.paths, r2.changes.paths());
    assert_eq!(publish.at, r2.created_at);

    // A discarded draft's rows stay untied, under the discard's own row.
    let d3 = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "b {}")])
        .await
        .unwrap();
    assert_ne!(d3.id, d2.id, "a new draft is a new row");
    h.themes
        .discard_draft(&h.admin, THEME, d3.version)
        .await
        .unwrap();
    let rows = trail(h).await;
    assert_eq!(
        summary(&rows[4..]),
        [
            (Some(ThemeAction::Write), vec![CSS.to_owned()], 0),
            (Some(ThemeAction::Discard), vec![], 0),
        ]
    );
    assert!(rows[4..].iter().all(|r| r.draft == d3.id.0));
    // Nothing a later publish could tie: the discarded draft's rows name a row that is gone.
    let d4 = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "c {}")])
        .await
        .unwrap();
    h.themes
        .publish(&h.admin, THEME, d4.version, "m")
        .await
        .unwrap();
    let rows = trail(h).await;
    assert!(rows[4..6].iter().all(|r| r.revision == 0));
    assert_eq!(
        summary(&rows[6..]).iter().map(|r| r.2).collect::<Vec<_>>(),
        [3, 3]
    );
}

pub(super) async fn a_refused_change_writes_no_audit_row(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let before = trail(h).await.len();
    let stale = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "b {}")])
        .await;
    assert!(matches!(stale, Err(StoredThemeError::Conflict(_))));
    h.gate.problems.lock().push(Problem {
        check: "render".into(),
        path: Some("base.html".into()),
        line: None,
        message: "broken".into(),
        severity: Severity::Error,
    });
    let blocked = h.themes.publish(&h.admin, THEME, draft.version, "m").await;
    assert!(matches!(
        blocked,
        Err(StoredThemeError::InvalidInput { .. })
    ));
    assert_eq!(trail(h).await.len(), before);
}

pub(super) async fn a_first_write_that_never_landed_leaves_no_draft(h: &Harness) {
    h.start(THEME).await;
    // The first write opens its draft row, then its write is lost before the commit.
    let mut held = h.interposer.hold_transaction_after(1);
    let change = [write(CSS, "a {}")];
    let (lost, ()) = tokio::join!(h.themes.write_files(&h.admin, THEME, 0, &change), async {
        held.reached().await;
        held.fail();
    });
    assert!(lost.is_err());
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        None,
        "an opened row is no draft"
    );
    assert!(matches!(
        h.themes.read_file(THEME, At::Draft, CSS).await,
        Err(StoredThemeError::NotFound(_))
    ));
    assert!(trail(h).await.is_empty());

    // Live moves on (a deploy changes theme.toml); the next first write starts from it.
    let state = h.state(THEME).await;
    let r1 = h.themes.revision(THEME, 1).await.unwrap();
    let old_toml = h
        .themes
        .read_file(THEME, At::Live, "theme.toml")
        .await
        .unwrap()
        .bytes;
    let new_toml = b"id = \"bold\"\nname = \"Bolder\"\n".to_vec();
    let mut tree = r1.tree.clone();
    tree.insert("theme.toml".into(), super::super::TreeEntry::of(&new_toml));
    let bytes = BTreeMap::from([(super::super::sha256_hex(&new_toml), new_toml.clone())]);
    let deploy = RevisionMeta::system(Source::Deploy, "base-1", "deploy");
    h.themes
        .commit_revision(&state, tree, deploy, Default::default(), None, &bytes)
        .await
        .unwrap();

    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &change)
        .await
        .unwrap();
    assert_eq!((draft.version, draft.from_revision), (1, 2));
    assert_eq!(
        h.themes
            .read_file(THEME, At::Draft, "theme.toml")
            .await
            .unwrap()
            .bytes,
        new_toml
    );
    assert_eq!(
        h.refs(&old_toml).await,
        Some(1),
        "only r1 still names the old file"
    );
    assert_eq!(
        h.refs(&new_toml).await,
        Some(2),
        "r2 and the draft name the new one"
    );
    assert_eq!(
        summary(&trail(h).await),
        [(Some(ThemeAction::Write), vec![CSS.to_owned()], 0)]
    );
}
