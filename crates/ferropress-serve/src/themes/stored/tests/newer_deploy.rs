//! A conflict the draft resolved, then a newer deploy (`docs/design/theme-editing.md`,
//! section 3.4, step 4): the newer deploy's conflict on the same path is a question of its
//! own, so the conflict list shows it rather than the draft's answer to the older one; and a
//! newer deploy that asks the very question the draft already answered keeps that answer,
//! when listed and when brought into the draft.

use super::super::{
    BootAction, Choice, ConflictOrigin, ConflictSides, RebaseOutcome, RebaseTarget, Resolution,
};
use super::folders::{changed, edit, hash, local, original, v1};
use super::*;

/// Each side's text, `None` where absent.
fn texts(c: &ConflictSides) -> [Option<String>; 3] {
    let text = |side: &Option<super::super::FileAt>| {
        side.as_ref()
            .map(|f| String::from_utf8(f.bytes.clone()).expect("UTF-8"))
    };
    [text(&c.base), text(&c.ours), text(&c.theirs)]
}

/// Live edits `home.html` (edit 2); a deploy (v2) changes it differently (edit 1) and
/// waits; the draft brings it in and keeps ours. Returns v2.
async fn kept_ours_against_a_deploy(h: &Harness) -> crate::themes::files::ThemeFiles {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("home.html", &edit("home.html", 2)).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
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
    h.themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            rebased.draft.version,
            &[("home.html".to_owned(), Resolution::KeepOurs)],
        )
        .await
        .unwrap();
    v2
}

pub(super) async fn a_newer_deploys_conflict_shows_over_an_older_resolution(h: &Harness) {
    let v2 = kept_ours_against_a_deploy(h).await;
    // A newer deploy changes home.html again (edit 4), before the draft publishes.
    let v3 = changed(&v2, &[("home.html", Some(&edit("home.html", 4)))]);
    h.boot(&v3, None).await;

    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1, "{sides:?}");
    assert_eq!(
        (sides[0].origin, sides[0].resolved),
        (ConflictOrigin::Deploy, None),
        "the newer deploy's question, not the draft's answer to the older one"
    );
    assert_eq!(
        texts(&sides[0]),
        [
            Some(original("home.html")),
            Some(edit("home.html", 2)),
            Some(edit("home.html", 4)),
        ],
        "base, live, the newest files"
    );

    // The draft's choice was made against edit 1, which nobody sees any more: choosing again
    // there is refused rather than resolved from the draft's old sides, so "theirs" never
    // lands as edit 1 while the screen shows edit 4.
    let before = h.themes.draft(THEME).await.unwrap().unwrap();
    let refused = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            before.version,
            &[("home.html".to_owned(), Resolution::TakeTheirs)],
        )
        .await;
    assert!(
        matches!(&refused, Err(e) if e.code() == "invalid_input"),
        "{refused:?}"
    );
    assert_eq!(
        h.themes.draft(THEME).await.unwrap().unwrap(),
        before,
        "the draft is unchanged"
    );

    // Brought into the draft: asked again against the newest files, with the version the
    // draft chose as ours, so nothing the person chose is lost.
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(rebased.conflicts.len(), 1);
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(
        (sides[0].origin, sides[0].resolved),
        (ConflictOrigin::Draft, None)
    );
    assert_eq!(texts(&sides[0])[1], Some(edit("home.html", 2)));
    assert_eq!(texts(&sides[0])[2], Some(edit("home.html", 4)));
}

pub(super) async fn a_newer_deploy_asking_the_same_question_keeps_the_answer(h: &Harness) {
    let v2 = kept_ours_against_a_deploy(h).await;
    // A newer deploy that leaves home.html as v2 had it, changing another file.
    let v3 = changed(&v2, &[("single.html", Some(&edit("single.html", 1)))]);
    h.boot(&v3, None).await;

    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1, "{sides:?}");
    assert_eq!(
        (sides[0].origin, sides[0].resolved),
        (ConflictOrigin::Draft, Some(Choice::KeepOurs)),
        "the same question, answered already"
    );

    // Brought into the draft: the answer stands, so nothing is asked again and the draft
    // publishes onto the newest files with live's edit kept.
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(rebased.conflicts, Vec::new(), "not asked again");
    assert_eq!(
        rebased
            .draft
            .resolutions
            .iter()
            .map(|r| (r.path.as_str(), r.choice))
            .collect::<Vec<_>>(),
        [("home.html", Choice::KeepOurs)],
        "the choice is kept"
    );
    let revision = h.publish_draft().await;
    assert_eq!(revision.base_hash, super::folders::hash(&v3));
    assert_eq!(
        revision.tree.get("home.html"),
        Some(&super::super::TreeEntry::of(
            edit("home.html", 2).as_bytes()
        ))
    );
    assert_eq!(
        revision.tree.get("single.html"),
        Some(&super::super::TreeEntry::of(
            edit("single.html", 1).as_bytes()
        ))
    );
}

/// A draft rebased onto files chosen from an older deploy (vc) settles against the newest
/// files there were when it chose (v2): publishing it takes the chosen files and drops that
/// waiting deploy, so the deploy's conflict does not hide the draft's choice, and the choice
/// can still be changed.
pub(super) async fn a_deploy_passed_over_by_a_chosen_base_keeps_the_choice_shown(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("home.html", &edit("home.html", 2)).await;
    let vc = changed(&v1, &[("home.html", Some(&edit("home.html", 3)))]);
    let held = h.boot(&vc, None).await;
    assert!(
        matches!(held.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{held:?}"
    );
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    let held = h.boot(&v2, None).await;
    assert!(
        matches!(held.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{held:?}"
    );

    let on_vc = local(&vc);
    let chosen = h
        .themes
        .rebase_draft(
            &h.admin,
            THEME,
            RebaseTarget::Files {
                seen_base: &hash(&vc),
                local: &on_vc,
            },
        )
        .await
        .unwrap();
    assert_eq!(chosen.draft.chosen_base, hash(&vc));
    assert_eq!(chosen.draft.newest_at_choice, hash(&v2));
    assert_eq!(
        chosen
            .conflicts
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["home.html"]
    );
    let resolved = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            chosen.draft.version,
            &[("home.html".to_owned(), Resolution::KeepOurs)],
        )
        .await
        .unwrap();

    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1, "{sides:?}");
    assert_eq!(
        (sides[0].origin, sides[0].resolved),
        (ConflictOrigin::Draft, Some(Choice::KeepOurs)),
        "the draft's choice, not the deploy it passed over"
    );
    assert_eq!(texts(&sides[0])[2], Some(edit("home.html", 3)));

    // The choice can be changed, and changed back.
    let again = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            resolved.version,
            &[("home.html".to_owned(), Resolution::TakeTheirs)],
        )
        .await
        .unwrap();
    h.themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            again.version,
            &[("home.html".to_owned(), Resolution::KeepOurs)],
        )
        .await
        .unwrap();

    let revision = h.publish_draft().await;
    assert_eq!(revision.base_hash, hash(&vc));
    assert_eq!(
        revision.tree.get("home.html"),
        Some(&super::super::TreeEntry::of(
            edit("home.html", 2).as_bytes()
        ))
    );
}

/// Live edits `single.html` (edit 2); a deploy (v2) changes it differently (edit 1) and
/// `home.html` too (edit 1), and waits on single.html's conflict.
async fn a_deploy_held_on_single(h: &Harness) -> crate::themes::files::ThemeFiles {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("single.html", &edit("single.html", 2)).await;
    let v2 = changed(
        &v1,
        &[
            ("single.html", Some(&edit("single.html", 1))),
            ("home.html", Some(&edit("home.html", 1))),
        ],
    );
    let held = h.boot(&v2, None).await;
    assert!(
        matches!(held.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{held:?}"
    );
    v2
}

/// The paths, origins and choices of a conflict list.
fn listed(sides: &[ConflictSides]) -> Vec<(&str, ConflictOrigin, Option<Choice>)> {
    sides
        .iter()
        .map(|c| (c.path.as_str(), c.origin, c.resolved))
        .collect()
}

/// The waiting deploy changes a file only the draft edited: bringing it in asks about that
/// file, so the list asks before the rebase too, with the draft's version as ours, rather
/// than showing nothing there until the rebase.
pub(super) async fn a_deploys_conflict_with_the_drafts_own_edit_shows_before_the_rebase(
    h: &Harness,
) {
    a_deploy_held_on_single(h).await;
    h.draft_write("home.html", &edit("home.html", 3)).await;

    let before = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(
        listed(&before),
        [
            ("home.html", ConflictOrigin::Deploy, None),
            ("single.html", ConflictOrigin::Deploy, None),
        ]
    );
    assert_eq!(
        texts(&before[0]),
        [
            Some(original("home.html")),
            Some(edit("home.html", 3)),
            Some(edit("home.html", 1)),
        ],
        "base, the draft's edit, the newest files"
    );

    // The rebase asks exactly what was listed.
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let after = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(rebased.conflicts.len(), 2);
    assert_eq!(
        listed(&after),
        [
            ("home.html", ConflictOrigin::Draft, None),
            ("single.html", ConflictOrigin::Draft, None),
        ]
    );
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(texts(b), texts(a), "{}", b.path);
    }
}

/// The draft kept its own edit of `home.html` against one deploy (v2); a newer deploy (v3)
/// changes home.html again. Live never edited home.html, so the deploy's conflicts against
/// live say nothing there, but bringing v3 into the draft asks again: the list shows that
/// question in place of the old choice, and the old choice can't be changed.
pub(super) async fn a_choice_against_the_drafts_own_edit_gives_way_to_a_newer_deploy(h: &Harness) {
    let v2 = a_deploy_held_on_single(h).await;
    h.draft_write("home.html", &edit("home.html", 3)).await;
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
            &[
                ("home.html".to_owned(), Resolution::KeepOurs),
                ("single.html".to_owned(), Resolution::KeepOurs),
            ],
        )
        .await
        .unwrap();
    let v3 = changed(&v2, &[("home.html", Some(&edit("home.html", 4)))]);
    h.boot(&v3, None).await;

    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(
        listed(&sides),
        [
            ("home.html", ConflictOrigin::Deploy, None),
            ("single.html", ConflictOrigin::Draft, Some(Choice::KeepOurs)),
        ],
        "v3 asks again about home.html; single.html's question is the same, answered"
    );
    assert_eq!(
        texts(&sides[0]),
        [
            Some(edit("home.html", 1)),
            Some(edit("home.html", 3)),
            Some(edit("home.html", 4)),
        ],
        "base (the files the draft sits on), the draft's version, the newest files"
    );

    let refused = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            resolved.version,
            &[("home.html".to_owned(), Resolution::TakeTheirs)],
        )
        .await;
    assert!(
        matches!(&refused, Err(e) if e.code() == "invalid_input"),
        "{refused:?}"
    );

    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let after = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(
        rebased
            .conflicts
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["home.html"]
    );
    assert_eq!(
        listed(&after),
        [
            ("home.html", ConflictOrigin::Draft, None),
            ("single.html", ConflictOrigin::Draft, Some(Choice::KeepOurs)),
        ]
    );
    assert_eq!(
        texts(&after[0]),
        texts(&sides[0]),
        "the rebase asks what was listed"
    );
}
