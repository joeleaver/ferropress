//! A deploy at boot (`docs/design/theme-editing.md`, sections 3.3 and 3.4): first boot, the
//! newest-base rule and its build stamps, the rebase table case by case, instances racing,
//! an older image restarting, snapshot byte repair, and a folder shadowing a store-owned
//! theme (Q10).

use super::super::{
    BootAction, NewLineage, Origin, RebaseOutcome, RevisionMeta, Source, Tree, blob_key,
};
use super::folders::{changed, edit, folder, hash, original, v1};
use super::*;
use ferropress_core::ports::BlobStore;

/// The deploy JSON's `merged` flag of `revision`.
fn merged(revision: &super::super::Revision) -> bool {
    revision.deploy.as_ref().expect("a deploy revision")["merged"]
        .as_bool()
        .expect("a merged flag")
}

/// The published revision of a boot that rebased, or a panic naming what it did instead.
fn published(action: &BootAction) -> &super::super::Revision {
    match action {
        BootAction::Rebased(RebaseOutcome::Published { revision, .. }) => revision,
        other => panic!("expected a deploy revision, got {other:?}"),
    }
}

pub(super) async fn first_boot_records_r1_and_its_base(h: &Harness) {
    let files = v1();
    let report = h.boot(&files, None).await;
    let BootAction::Created(r1) = &report.action else {
        panic!("expected a first boot, got {report:?}");
    };
    assert!(report.recorded);
    assert_eq!((r1.number, r1.source), (1, Source::Deploy));
    assert_eq!(r1.base_hash, hash(&files));
    assert_eq!(r1.tree, Tree::of_files(&files));
    assert!(!merged(r1));
    let state = h.state(THEME).await;
    assert_eq!((state.origin, state.live), (Origin::Files, 1));
    assert_eq!(state.newest_base, hash(&files));
    let bases = h.themes.bases(THEME).await.unwrap();
    assert_eq!(bases.len(), 1);
    assert_eq!(bases[0].tree, r1.tree);
    assert!(bases[0].newest_since.is_some());
    for sha in r1.tree.blobs() {
        assert!(h.blobs.exists(&blob_key(sha)).await.unwrap(), "{sha}");
    }
    let again = h.boot(&files, None).await;
    assert_eq!(again.action, BootAction::Rebased(RebaseOutcome::UpToDate));
    assert!(!again.recorded);
    assert_eq!(
        h.state(THEME).await,
        state,
        "a reboot on the same files writes nothing"
    );
}

pub(super) async fn instances_racing_on_a_first_boot_and_a_new_base_do_the_work_once(h: &Harness) {
    let (one, other) = (&h.themes, h.direct());
    let v1 = v1();
    let f1 = folder(&v1);
    let (a, b) = tokio::join!(
        one.check_base(&f1, None, &h.site),
        other.check_base(&f1, None, &h.site)
    );
    let actions = [a.unwrap().action, b.unwrap().action];
    let created = actions
        .iter()
        .filter(|a| matches!(a, BootAction::Created(_)))
        .count();
    assert_eq!(created, 1, "{actions:?}");
    assert!(
        actions.contains(&BootAction::Rebased(RebaseOutcome::UpToDate)),
        "{actions:?}"
    );
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    let f2 = folder(&v2);
    let (a, b) = tokio::join!(
        one.check_base(&f2, None, &h.site),
        other.check_base(&f2, None, &h.site)
    );
    let actions = [a.unwrap().action, b.unwrap().action];
    let deployed: Vec<u64> = actions
        .iter()
        .filter_map(|a| match a {
            BootAction::Rebased(RebaseOutcome::Published { revision, .. }) => Some(revision.number),
            _ => None,
        })
        .collect();
    assert_eq!(deployed, [2], "{actions:?}");
    let state = h.state(THEME).await;
    assert_eq!((state.head, state.live), (2, 2), "no gap and no duplicate");
    assert_eq!(state.newest_base, hash(&v2));
    assert_eq!(h.themes.bases(THEME).await.unwrap().len(), 2);
}

pub(super) async fn an_unedited_theme_follows_its_files(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let v2 = changed(
        &v1,
        &[
            ("home.html", Some(&edit("home.html", 1))),
            ("404.html", None),
        ],
    );
    let report = h.boot(&v2, None).await;
    assert!(report.recorded);
    let BootAction::Rebased(RebaseOutcome::Published { revision, report }) = &report.action else {
        panic!("expected a deploy revision, got {report:?}");
    };
    assert!(report.is_none(), "an unedited theme's files skip the gate");
    assert_eq!((revision.number, revision.source), (2, Source::Deploy));
    assert_eq!(
        revision.tree,
        Tree::of_files(&v2),
        "the files exactly, a delete too"
    );
    assert_eq!(revision.base_hash, hash(&v2));
    assert!(!merged(revision));
    assert_eq!(h.state(THEME).await.live, 2);
}

pub(super) async fn a_clean_edited_theme_merges_through_the_gate(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("single.html", &edit("single.html", 1)).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    let report = h.boot(&v2, None).await;
    let BootAction::Rebased(RebaseOutcome::Published { revision, report }) = &report.action else {
        panic!("expected a merged deploy revision, got {report:?}");
    };
    assert!(report.as_ref().expect("the gate ran").passed());
    assert_eq!((revision.number, revision.source), (3, Source::Deploy));
    assert!(merged(revision));
    assert_eq!(revision.base_hash, hash(&v2));
    let expected = changed(&v2, &[("single.html", Some(&edit("single.html", 1)))]);
    assert_eq!(
        revision.tree,
        Tree::of_files(&expected),
        "both changes, neither lost"
    );
    assert_eq!(revision.author_name, "", "authored by the system");
    let state = h.state(THEME).await;
    assert_eq!((state.live, state.pending_rebase.clone()), (3, None));
}

pub(super) async fn a_conflict_waits_and_live_keeps_serving(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let live = h.publish_edit("home.html", &edit("home.html", 2)).await;
    let v2 = changed(
        &v1,
        &[
            ("home.html", Some(&edit("home.html", 1))),
            ("single.html", Some(&edit("single.html", 1))),
        ],
    );
    let report = h.boot(&v2, None).await;
    let BootAction::Rebased(RebaseOutcome::Held(held)) = &report.action else {
        panic!("expected the rebase to wait, got {report:?}");
    };
    let conflicts: Vec<&str> = held.conflicts().iter().map(|c| c.path.as_str()).collect();
    assert_eq!(conflicts, ["home.html"]);
    assert_eq!(held.merge.taken, ["single.html"]);
    assert!(held.rejected.is_empty() && held.older_versions.is_empty());
    assert_eq!(
        (held.from_base.as_str(), held.onto.as_str()),
        (&*hash(&v1), &*hash(&v2))
    );
    let state = h.state(THEME).await;
    assert_eq!(
        state.live, live.number,
        "the edited live revision keeps serving"
    );
    assert_eq!(state.newest_base, hash(&v2));
    assert_eq!(
        h.themes.pending_rebase(THEME).await.unwrap().as_ref(),
        Some(held),
        "the pending rebase reads back as computed at boot"
    );
    let again = h.boot(&v2, None).await;
    assert_eq!(
        again.action,
        BootAction::Rebased(RebaseOutcome::AlreadyPending)
    );
    assert_eq!(
        h.state(THEME).await,
        state,
        "a held rebase is not recorded twice"
    );
}

pub(super) async fn a_file_going_back_to_an_older_version_waits(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("404.html", &edit("404.html", 1)).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    published(&h.boot(&v2, None).await.action);
    // A revert in git: home.html goes back to v1's version while single.html moves on.
    let v3 = changed(
        &v2,
        &[
            ("home.html", Some(&original("home.html"))),
            ("single.html", Some(&edit("single.html", 1))),
        ],
    );
    let report = h.boot(&v3, None).await;
    let BootAction::Rebased(RebaseOutcome::Held(held)) = &report.action else {
        panic!("expected the older version to wait, got {report:?}");
    };
    assert!(held.conflicts().is_empty());
    assert_eq!(held.older_versions, ["home.html"]);
    assert_eq!(
        h.state(THEME).await.live,
        3,
        "the merge of v2 keeps serving"
    );
}

pub(super) async fn the_build_stamp_orders_bases(h: &Harness) {
    let v1 = v1();
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    h.boot(&v1, Some(2_000)).await;
    // An image built before v1's boots late: its base is recorded, not made newest.
    let late = h.boot(&v2, Some(1_000)).await;
    assert!(late.recorded);
    assert_eq!(late.action, BootAction::Older);
    let state = h.state(THEME).await;
    assert_eq!((state.newest_base.clone(), state.live), (hash(&v1), 1));
    assert_eq!(h.boot(&v2, Some(1_000)).await.action, BootAction::Older);
    // The same files rebuilt later (a newer stamp) become newest and go live.
    let rebuilt = h.boot(&v2, Some(3_000)).await;
    assert!(!rebuilt.recorded);
    assert_eq!(published(&rebuilt.action).base_hash, hash(&v2));
    let state = h.state(THEME).await;
    assert_eq!(
        (state.newest_base, state.newest_built_at),
        (hash(&v2), Some(3_000))
    );
}

pub(super) async fn stamped_bases_bring_older_versions_back_without_waiting(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, Some(1_000)).await;
    h.publish_edit("404.html", &edit("404.html", 1)).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    published(&h.boot(&v2, Some(2_000)).await.action);
    let v3 = changed(&v2, &[("home.html", Some(&original("home.html")))]);
    let revision = published(&h.boot(&v3, Some(3_000)).await.action).clone();
    assert!(
        merged(&revision),
        "both stamped, the order is known: the revert ships"
    );
    assert_eq!(
        revision.tree.get("home.html"),
        Tree::of_files(&v1).get("home.html")
    );
}

pub(super) async fn an_older_image_restarting_changes_nothing(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    published(&h.boot(&v2, None).await.action);
    let state = h.state(THEME).await;
    let report = h.boot(&v1, None).await;
    assert_eq!(report.action, BootAction::Older);
    assert!(!report.recorded);
    assert_eq!(
        h.state(THEME).await,
        state,
        "v2 keeps serving from the store"
    );
}

pub(super) async fn missing_snapshot_bytes_are_repaired_at_boot(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    published(&h.boot(&v2, None).await.action);
    // A writer that crashed between its commit and its byte write (section 11.8).
    let old_home = Tree::of_files(&v1).get("home.html").unwrap().sha256.clone();
    let new_home = Tree::of_files(&v2).get("home.html").unwrap().sha256.clone();
    for sha in [&old_home, &new_home] {
        h.blobs.delete(&blob_key(sha)).await.unwrap();
    }
    let older = h.boot(&v1, None).await;
    assert_eq!(
        (older.action.clone(), older.repaired_blobs),
        (BootAction::Older, 1)
    );
    let newest = h.boot(&v2, None).await;
    assert_eq!(newest.repaired_blobs, 1);
    for sha in [&old_home, &new_home] {
        assert!(h.blobs.exists(&blob_key(sha)).await.unwrap(), "{sha}");
    }
    assert_eq!(h.boot(&v2, None).await.repaired_blobs, 0);
}

pub(super) async fn an_exported_change_comes_home_and_dissolves(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let live = h.publish_edit("404.html", &edit("404.html", 1)).await;
    // The export applied to a copy of the folder, written directly, and redeployed.
    let v2 = changed(&v1, &[("404.html", Some(&edit("404.html", 1)))]);
    let revision = published(&h.boot(&v2, None).await.action).clone();
    assert!(merged(&revision));
    assert_eq!(revision.tree, live.tree, "the same files");
    assert_eq!(
        revision.tree_hash, revision.base_hash,
        "no longer customized"
    );
    let status = h
        .themes
        .status(THEME, &super::folders::local(&v2))
        .await
        .unwrap()
        .unwrap();
    assert!(!status.customized);
}

pub(super) async fn a_folder_shadowing_a_store_owned_theme_is_skipped(h: &Harness) {
    let mut meta = RevisionMeta::system(Source::Import, "", "Imported");
    meta.deploy = None;
    let lineage = NewLineage {
        theme_id: THEME.to_owned(),
        origin: Origin::Store,
        name: "Stored".to_owned(),
        meta,
        newest_built_at: None,
    };
    h.themes.create_lineage(&lineage, &v1()).await.unwrap();
    let state = h.state(THEME).await;
    let v2 = changed(&v1(), &[("home.html", Some(&edit("home.html", 1)))]);
    let report = h.boot(&v2, None).await;
    assert_eq!(report.action, BootAction::ShadowedByStore);
    assert_eq!(h.state(THEME).await, state);
    assert!(h.themes.bases(THEME).await.unwrap().is_empty());
    let status = h
        .themes
        .status(THEME, &super::folders::local(&v2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (status.origin, status.lineage, status.local),
        (
            Origin::Store,
            None,
            Some(super::super::LocalFiles::ShadowedByStore {
                dir: folder(&v2).dir
            })
        )
    );
}
