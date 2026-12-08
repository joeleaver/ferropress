//! A conflict the draft resolved, then a newer deploy (`docs/design/theme-editing.md`,
//! section 3.4, step 4): the newer deploy's conflict on the same path is a question of its
//! own, so the conflict list shows it rather than the draft's answer to the older one; and a
//! newer deploy that asks the very question the draft already answered keeps that answer,
//! when listed and when brought into the draft.

use super::super::{
    BootAction, Choice, ConflictOrigin, ConflictSides, RebaseOutcome, RebaseTarget, Resolution,
};
use super::folders::{changed, edit, original, v1};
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
