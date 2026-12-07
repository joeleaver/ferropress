//! Conflicts a draft holds across later changes (`docs/design/theme-editing.md`, section
//! 3.4, step 4): a conflict stays open until a person resolves it, whatever else is
//! brought into the draft meanwhile, and a resolved one keeps its three sides until the
//! draft publishes, so the choice can be changed back exactly.

use super::super::{
    BootAction, RebaseOutcome, RebaseTarget, RevertMode, RevertRequest, Reverted, TreeEntry,
};
use super::folders::{changed, edit, original, v1};
use super::*;

fn entry(text: &str) -> Option<TreeEntry> {
    Some(TreeEntry::of(text.as_bytes()))
}

/// An `edits_only` revert that conflicts on `home.html`, made while live holds its own edit
/// of that file. Returns the files the revert rebased onto (v2).
///
/// - r2 edits `home.html` (edit 1) on v1: the revision reverted to.
/// - r3 takes it back to v1's, so v2 (`home.html` edit 3) goes live on its own as r4.
/// - r5 edits `home.html` live on v2 (edit 2).
/// - Reverting to r2 `edits_only` rebases r2's edit onto v2: `home.html` conflicts between
///   r2's edit and v2's, and the draft holds r2's.
async fn revert_conflicting_with_a_live_edit(h: &Harness) -> crate::themes::files::ThemeFiles {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("home.html", &edit("home.html", 1)).await;
    h.publish_edit("home.html", &original("home.html")).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 3)))]);
    let report = h.boot(&v2, None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "an unedited theme follows its files: {report:?}"
    );
    h.publish_edit("home.html", &edit("home.html", 2)).await;
    let request = RevertRequest {
        to: 2,
        mode: Some(RevertMode::EditsOnly),
        message: "",
        into_draft: false,
    };
    let Reverted::IntoDraft { draft, conflicts } = h
        .themes
        .revert(&h.admin, THEME, request, &h.site)
        .await
        .unwrap()
    else {
        panic!("a conflicted edits_only revert goes into the draft")
    };
    assert_eq!(conflicts.len(), 1);
    let c = &conflicts[0];
    assert_eq!(c.path, "home.html");
    assert_eq!(c.base, entry(&original("home.html")));
    assert_eq!(c.ours, entry(&edit("home.html", 1)));
    assert_eq!(c.theirs, entry(&edit("home.html", 3)));
    assert_eq!(
        draft.tree.get("home.html"),
        entry(&edit("home.html", 1)).as_ref()
    );
    v2
}

pub(super) async fn a_reverts_held_conflict_survives_an_unrelated_deploy(h: &Harness) {
    let v2 = revert_conflicting_with_a_live_edit(h).await;
    // A deploy that leaves home.html alone goes live on its own (the live edit merges).
    let v3 = changed(&v2, &[("single.html", Some(&edit("single.html", 1)))]);
    let report = h.boot(&v3, None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "{report:?}"
    );
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let paths: Vec<&str> = rebased.conflicts.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(
        paths,
        ["home.html"],
        "nobody chose between the revert's home.html and the files'"
    );
    let c = &rebased.conflicts[0];
    assert_eq!(c.base, entry(&original("home.html")));
    assert_eq!(c.ours, entry(&edit("home.html", 1)), "the revert's version");
    assert_eq!(
        c.theirs,
        entry(&edit("home.html", 3)),
        "the files' version, which the deploy did not move"
    );
    assert_eq!(
        rebased.draft.tree.get("home.html"),
        entry(&edit("home.html", 1)).as_ref(),
        "the draft still holds the revert's version"
    );
    assert_eq!(
        rebased.draft.tree.get("single.html"),
        entry(&edit("single.html", 1)).as_ref(),
        "and the deploy's change"
    );
    assert!(rebased.draft.has_conflicts());
}

pub(super) async fn a_reverts_held_conflict_follows_a_deploy_that_moves_it(h: &Harness) {
    let v2 = revert_conflicting_with_a_live_edit(h).await;
    // A deploy that moves home.html again: the live edit conflicts with it and waits.
    let v3 = changed(&v2, &[("home.html", Some(&edit("home.html", 4)))]);
    let report = h.boot(&v3, None).await;
    assert!(
        matches!(report.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{report:?}"
    );
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(rebased.conflicts.len(), 1);
    let c = &rebased.conflicts[0];
    assert_eq!(c.path, "home.html");
    assert_eq!(
        c.base,
        entry(&original("home.html")),
        "the base the revert's edit was made on, not live's"
    );
    assert_eq!(
        c.ours,
        entry(&edit("home.html", 1)),
        "still the revert's version"
    );
    assert_eq!(
        c.theirs,
        entry(&edit("home.html", 4)),
        "the newest files' version"
    );
}
