//! Conflict resolutions as records (`docs/design/theme-editing.md`, section 3.4): a file a
//! person chose at a conflict keeps the "older version" rule after the theme's live tree is
//! back to exactly its files, for as long as the live revision still holds the version
//! chosen.

use super::super::{
    BootAction, Choice, ConflictResolution, ConflictSource, FileConflict, RebaseOutcome,
    RebaseTarget, Resolution, Revision, Source, Tree, TreeEntry, sha256_hex,
};
use super::folders::{changed, edit, hash, original, v1};
use super::*;
use crate::themes::files::ThemeFiles;

/// Boot v1, publish a live edit of `home.html`, boot v2 (which changes `home.html` the other
/// way and `single.html`), and resolve the held conflict by taking v2's `home.html`. The
/// published revision's tree is v2's exactly. Returns v2 and that revision.
async fn took_theirs(h: &Harness) -> (ThemeFiles, Revision) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("home.html", &edit("home.html", 2)).await;
    let v2 = changed(
        &v1,
        &[
            ("home.html", Some(&edit("home.html", 1))),
            ("single.html", Some(&edit("single.html", 1))),
        ],
    );
    let report = h.boot(&v2, None).await;
    assert!(
        matches!(report.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{report:?}"
    );
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let resolved = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            rebased.draft.version,
            &[("home.html".to_owned(), Resolution::TakeTheirs)],
        )
        .await
        .unwrap();
    let chosen = ConflictResolution {
        path: "home.html".to_owned(),
        choice: Choice::TakeTheirs,
        base: hash(&v2),
        sha256: Some(sha256_hex(edit("home.html", 1).as_bytes())),
        conflict: None,
    };
    let sides = FileConflict {
        path: "home.html".to_owned(),
        base: Some(TreeEntry::of(original("home.html").as_bytes())),
        ours: Some(TreeEntry::of(edit("home.html", 2).as_bytes())),
        theirs: Some(TreeEntry::of(edit("home.html", 1).as_bytes())),
        source: ConflictSource::Rebase,
    };
    assert_eq!(
        resolved.resolutions,
        [ConflictResolution {
            conflict: Some(sides),
            ..chosen.clone()
        }],
        "the draft records it, with the conflict's sides"
    );
    let revision = h.publish_draft().await;
    assert_eq!(revision.tree, Tree::of_files(&v2), "exactly the files");
    assert_eq!(
        revision.resolutions,
        [chosen],
        "the revision records the choice, without the sides"
    );
    (v2, revision)
}

pub(super) async fn a_file_taken_from_the_files_still_waits_when_it_goes_back(h: &Harness) {
    let (v2, taken) = took_theirs(h).await;
    // v3 takes home.html back to v1's version (a revert in git, or a late older image) and
    // moves 404.html forward.
    let v3 = changed(
        &v2,
        &[
            ("home.html", Some(&original("home.html"))),
            ("404.html", Some(&edit("404.html", 1))),
        ],
    );
    let report = h.boot(&v3, None).await;
    let BootAction::Rebased(RebaseOutcome::Held(pending)) = &report.action else {
        panic!("a file a person chose going back must wait, got {report:?}");
    };
    assert_eq!(pending.older_versions, ["home.html"]);
    assert!(pending.conflicts().is_empty());
    let state = h.state(THEME).await;
    assert_eq!(state.live, taken.number, "live keeps serving");
    let read = h.themes.pending_rebase(THEME).await.unwrap().unwrap();
    assert_eq!(read.older_versions, ["home.html"]);
}

pub(super) async fn a_choice_lasts_while_the_file_holds_it(h: &Harness) {
    let (v2, taken) = took_theirs(h).await;
    // A deploy that leaves home.html alone publishes (nothing goes back) and carries the
    // choice forward.
    let v3 = changed(&v2, &[("404.html", Some(&edit("404.html", 1)))]);
    let report = h.boot(&v3, None).await;
    let BootAction::Rebased(RebaseOutcome::Published { revision, .. }) = &report.action else {
        panic!("expected a deploy revision, got {report:?}");
    };
    assert_eq!(revision.source, Source::Deploy);
    assert_eq!(revision.resolutions, taken.resolutions);
    // A deploy that moves home.html on ends the choice: the file is the files' again.
    let v4 = changed(&v3, &[("home.html", Some(&edit("home.html", 3)))]);
    let report = h.boot(&v4, None).await;
    let BootAction::Rebased(RebaseOutcome::Published { revision, .. }) = &report.action else {
        panic!("expected a deploy revision, got {report:?}");
    };
    assert!(
        revision.resolutions.is_empty(),
        "{:?}",
        revision.resolutions
    );
    // So a plain file theme again follows its files, back to an older version too.
    let v5 = changed(&v4, &[("home.html", Some(&original("home.html")))]);
    let report = h.boot(&v5, None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "{report:?}"
    );
}

pub(super) async fn writing_a_chosen_file_ends_the_choice(h: &Harness) {
    let (_, _) = took_theirs(h).await;
    let revision = h.publish_edit("home.html", &edit("home.html", 4)).await;
    assert!(
        revision.resolutions.is_empty(),
        "{:?}",
        revision.resolutions
    );
}
