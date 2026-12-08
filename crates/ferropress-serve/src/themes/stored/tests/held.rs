//! Conflicts a draft holds across later changes (`docs/design/theme-editing.md`, section
//! 3.4, step 4): a conflict stays open until a person resolves it, whatever else is
//! brought into the draft meanwhile, and a resolved one keeps its three sides until the
//! draft publishes, so the choice can be changed back exactly.

use super::super::{
    BootAction, Choice, Draft, RebaseOutcome, RebaseTarget, Resolution, RevertMode, RevertRequest,
    Reverted, TreeEntry,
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

/// The draft edits `home.html` (edit 5), then v2 changes it too (edit 1) and goes live on
/// its own (live was unedited). Bringing v2 into the draft conflicts on `home.html`: the
/// draft's edit against the files'. Returns the draft's version after the rebase.
async fn draft_edit_conflicting_with_a_deploy(h: &Harness) -> u64 {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.draft_write("home.html", &edit("home.html", 5)).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    let report = h.boot(&v2, None).await;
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
    assert_eq!(rebased.conflicts.len(), 1);
    assert_eq!(rebased.conflicts[0].ours, entry(&edit("home.html", 5)));
    assert_eq!(rebased.conflicts[0].theirs, entry(&edit("home.html", 1)));
    rebased.draft.version
}

async fn resolve(h: &Harness, version: u64, keep: Resolution) -> Draft {
    h.themes
        .resolve_conflicts(&h.admin, THEME, version, &[("home.html".to_owned(), keep)])
        .await
        .expect("resolve home.html")
}

pub(super) async fn changing_a_choice_back_to_ours_restores_the_drafts_own_edit(h: &Harness) {
    let version = draft_edit_conflicting_with_a_deploy(h).await;
    let mine = edit("home.html", 5);
    let took = resolve(h, version, Resolution::TakeTheirs).await;
    assert_eq!(
        took.tree.get("home.html"),
        entry(&edit("home.html", 1)).as_ref()
    );
    assert!(!took.has_conflicts());
    assert_eq!(
        h.refs(mine.as_bytes()).await,
        Some(1),
        "the draft keeps its own version's blob while it keeps the sides"
    );
    // Listed from the draft, with its own edit as ours and how it was resolved.
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(sides[0].resolved, Some(Choice::TakeTheirs));
    assert_eq!(
        sides[0].ours.as_ref().map(|f| f.bytes.clone()),
        Some(mine.clone().into_bytes())
    );

    // Change → Keep ours: the draft's own edit comes back, not live's version.
    let kept = resolve(h, took.version, Resolution::KeepOurs).await;
    assert_eq!(kept.tree.get("home.html"), entry(&mine).as_ref());
    assert_eq!(kept.resolutions.len(), 1);
    assert_eq!(kept.resolutions[0].choice, Choice::KeepOurs);

    // An edit of the resolved file keeps the sides too, and Keep ours still restores it.
    let other = edit("home.html", 6);
    let edited = h.draft_write("home.html", &other).await;
    assert_eq!(edited.resolutions[0].choice, Choice::Edited);
    assert_eq!(h.refs(mine.as_bytes()).await, Some(1));
    let kept = resolve(h, edited.version, Resolution::KeepOurs).await;
    assert_eq!(kept.tree.get("home.html"), entry(&mine).as_ref());
    assert_eq!(
        h.refs(other.as_bytes()).await,
        Some(0),
        "nothing names the abandoned edit"
    );

    // Publishing records the side chosen, without the sides, and drops the draft's names.
    let revision = h.publish_draft().await;
    assert_eq!(revision.tree.get("home.html"), entry(&mine).as_ref());
    assert_eq!(revision.resolutions.len(), 1);
    assert_eq!(revision.resolutions[0].choice, Choice::KeepOurs);
    assert_eq!(revision.resolutions[0].conflict, None);
    assert_eq!(h.refs(mine.as_bytes()).await, Some(1), "the revision's");
    assert_eq!(h.themes.conflict_sides(THEME).await.unwrap(), Vec::new());
}

pub(super) async fn an_edit_of_a_conflict_is_not_a_choice_in_the_revision(h: &Harness) {
    let version = draft_edit_conflicting_with_a_deploy(h).await;
    let draft = h.themes.draft(THEME).await.unwrap().unwrap();
    assert_eq!(draft.version, version);
    // Writing the conflicted file resolves it as an edit, keeping the sides to choose again.
    let merged = edit("home.html", 7);
    let edited = h.draft_write("home.html", &merged).await;
    assert!(!edited.has_conflicts());
    assert_eq!(edited.resolutions.len(), 1);
    assert_eq!(edited.resolutions[0].choice, Choice::Edited);
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides[0].resolved, Some(Choice::Edited));
    let revision = h.publish_draft().await;
    assert_eq!(revision.tree.get("home.html"), entry(&merged).as_ref());
    assert!(
        revision.resolutions.is_empty(),
        "{:?}",
        revision.resolutions
    );
    assert_eq!(
        h.refs(edit("home.html", 5).as_bytes()).await,
        Some(0),
        "the kept sides go with the draft"
    );
}

pub(super) async fn discarding_a_draft_drops_the_sides_it_kept(h: &Harness) {
    let version = draft_edit_conflicting_with_a_deploy(h).await;
    let took = resolve(h, version, Resolution::TakeTheirs).await;
    let mine = edit("home.html", 5);
    assert_eq!(h.refs(mine.as_bytes()).await, Some(1));
    h.themes
        .discard_draft(&h.admin, THEME, took.version)
        .await
        .unwrap();
    assert_eq!(h.refs(mine.as_bytes()).await, Some(0));
}
