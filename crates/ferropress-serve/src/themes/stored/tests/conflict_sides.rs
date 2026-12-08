//! Each conflicted file's three versions (`StoredThemes::conflict_sides`): the waiting
//! deploy's (against live with no draft), the draft's own once it is rebased (ours is then the draft's
//! version), and a resolved conflict listed from the draft, with how, until it publishes.

use super::super::{
    Choice, ConflictOrigin, ConflictSides, RebaseOutcome, RebaseTarget, Resolution,
};
use super::folders::{changed, edit, original, v1};
use super::*;
use crate::themes::stored::BootAction;

/// Each side's text, `None` where absent.
fn texts(c: &ConflictSides) -> [Option<String>; 3] {
    let text = |side: &Option<super::super::FileAt>| {
        side.as_ref()
            .map(|f| String::from_utf8(f.bytes.clone()).expect("UTF-8"))
    };
    [text(&c.base), text(&c.ours), text(&c.theirs)]
}

pub(super) async fn every_side_of_a_conflict_comes_with_its_bytes(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    assert_eq!(h.themes.conflict_sides(THEME).await.unwrap(), Vec::new());

    // Live edits home.html; the deploy changes it differently: the deploy's conflict.
    h.publish_edit("home.html", &edit("home.html", 2)).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    let report = h.boot(&v2, None).await;
    assert!(
        matches!(report.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{report:?}"
    );
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(
        (sides[0].path.as_str(), sides[0].origin),
        ("home.html", ConflictOrigin::Deploy)
    );
    assert_eq!(
        texts(&sides[0]),
        [
            Some(original("home.html")),
            Some(edit("home.html", 2)),
            Some(edit("home.html", 1)),
        ],
        "base, live, the new files"
    );
    let ours = sides[0].ours.as_ref().unwrap();
    assert_eq!(ours.size, ours.bytes.len() as u64);

    // A draft edit of the same file, then the rebase: the draft holds the conflict, and its
    // ours is the draft's version, not live's.
    h.draft_write("home.html", &edit("home.html", 3)).await;
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(sides[0].origin, ConflictOrigin::Draft);
    assert_eq!(texts(&sides[0])[1], Some(edit("home.html", 3)));
    assert_eq!(texts(&sides[0])[2], Some(edit("home.html", 1)));

    assert_eq!(sides[0].resolved, None, "open");

    // Resolved in the draft: still listed from the draft, with the draft's version as ours
    // and how it was resolved, so the choice can be changed back.
    h.themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            rebased.draft.version,
            &[("home.html".to_owned(), Resolution::TakeTheirs)],
        )
        .await
        .unwrap();
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(sides[0].origin, ConflictOrigin::Draft);
    assert_eq!(sides[0].resolved, Some(Choice::TakeTheirs));
    assert_eq!(
        texts(&sides[0]),
        [
            Some(original("home.html")),
            Some(edit("home.html", 3)),
            Some(edit("home.html", 1)),
        ]
    );

    // Published: nothing waits, nothing conflicts.
    h.publish_draft().await;
    assert_eq!(h.themes.conflict_sides(THEME).await.unwrap(), Vec::new());
}

pub(super) async fn a_side_that_lacks_the_file_is_absent(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    // Live deletes 404.html; the deploy changes it.
    let version = h
        .themes
        .draft(THEME)
        .await
        .unwrap()
        .map_or(0, |d| d.version);
    h.themes
        .write_files(
            &h.admin,
            THEME,
            version,
            &[super::super::FileChange::Delete {
                path: "404.html".to_owned(),
            }],
        )
        .await
        .expect("delete in the draft");
    h.publish_draft().await;
    h.boot(
        &changed(&v1, &[("404.html", Some(&edit("404.html", 1)))]),
        None,
    )
    .await;
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(
        texts(&sides[0]),
        [Some(original("404.html")), None, Some(edit("404.html", 1))]
    );
    assert_eq!(
        sides[0].merged, None,
        "a deleted side is the whole file's question"
    );
}

pub(super) async fn a_text_conflict_comes_with_a_proposed_merge(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    // Live adds a line at the top of home.html; the deploy adds one at the bottom and
    // changes 404.html's last line the way live also changed it, differently.
    let top = format!("{{# top #}}\n{}", original("home.html"));
    h.draft_write("home.html", &top).await;
    h.draft_write("404.html", &edit("404.html", 2)).await;
    h.publish_draft().await;
    let v2 = changed(
        &v1,
        &[
            ("home.html", Some(&edit("home.html", 1))),
            ("404.html", Some(&edit("404.html", 1))),
        ],
    );
    let report = h.boot(&v2, None).await;
    assert!(
        matches!(report.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{report:?}"
    );
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    let paths: Vec<&str> = sides.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["404.html", "home.html"]);

    // Both changed 404.html's end: the proposal marks the conflict.
    let marked = sides[0].merged.as_ref().expect("a text file is merged");
    assert_eq!(marked.conflicts, 1);
    assert_eq!(
        marked.text,
        format!(
            "{}<<<<<<< ours\n{{# edit 2 #}}\n=======\n{{# edit 1 #}}\n>>>>>>> theirs\n",
            original("404.html")
        )
    );
    // Different ends of home.html: the proposal is both changes.
    let clean = sides[1].merged.as_ref().expect("a text file is merged");
    assert!(clean.is_clean());
    assert_eq!(clean.text, format!("{{# top #}}\n{}", edit("home.html", 1)));
}

pub(super) async fn a_binary_conflict_has_no_proposal(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let ours = [PNG, b"ours"].concat();
    let version = h
        .themes
        .draft(THEME)
        .await
        .unwrap()
        .map_or(0, |d| d.version);
    h.themes
        .write_files(
            &h.admin,
            THEME,
            version,
            &[super::super::FileChange::Write {
                path: LOGO.to_owned(),
                content: ours.clone(),
            }],
        )
        .await
        .expect("write the logo");
    h.publish_draft().await;
    let mut map = v1.clone().into_map();
    map.insert(LOGO.to_owned(), [PNG, b"theirs"].concat());
    let v2 = crate::themes::files::ThemeFiles::new(map).unwrap();
    h.boot(&v2, None).await;
    let sides = h.themes.conflict_sides(THEME).await.unwrap();
    assert_eq!(sides.len(), 1);
    assert_eq!(sides[0].path, LOGO);
    assert_eq!(sides[0].ours.as_ref().map(|f| f.bytes.clone()), Some(ours));
    assert_eq!(sides[0].merged, None, "a binary file is never merged");
}
