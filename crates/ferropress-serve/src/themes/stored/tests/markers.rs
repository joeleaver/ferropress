//! A write that settles a conflict must not leave the conflict's markers in the file
//! (`super::super::markers`): refused with each marker line listed, whoever writes it (the
//! admin and MCP share this write); marker lines a side has of its own, and marker lines in
//! a file that is not conflicted, are written as any other line.

use super::super::{
    BootAction, Choice, Draft, FileChange, RebaseOutcome, RebaseTarget, StoredThemeError,
};
use super::folders::{changed, edit, original, v1};
use super::*;

/// Write `text` at `path` in the draft at its current version.
async fn try_write(h: &Harness, path: &str, text: &str) -> super::super::Result<Draft> {
    let version = h
        .themes
        .draft(THEME)
        .await
        .unwrap()
        .map_or(0, |d| d.version);
    h.themes
        .write_files(&h.admin, THEME, version, &[write(path, text)])
        .await
}

/// Live gives `home.html` the text `ours`; a deploy changes it to edit 1 and waits; the
/// draft brings it in and holds the conflict open.
async fn conflict_on_home(h: &Harness, ours: &str) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("home.html", ours).await;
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
    assert_eq!(rebased.conflicts.len(), 1);
}

pub(super) async fn a_write_with_the_conflicts_markers_is_refused(h: &Harness) {
    conflict_on_home(h, &edit("home.html", 2)).await;
    let proposal = h.themes.conflict_sides(THEME).await.unwrap()[0]
        .merged
        .clone()
        .expect("a text conflict has a proposal");
    assert_eq!(proposal.conflicts, 1);

    // The proposal written back as it is: refused, each marker line named.
    let refused = try_write(h, "home.html", &proposal.text).await;
    let Err(StoredThemeError::InvalidInput {
        field, problems, ..
    }) = &refused
    else {
        panic!("a write holding the markers is refused: {refused:?}")
    };
    assert_eq!(field.as_deref(), Some("home.html"));
    let marked: Vec<(&str, Option<usize>)> = problems
        .iter()
        .map(|p| (p.check.as_str(), p.line))
        .collect();
    let lines: Vec<usize> = proposal
        .text
        .lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("<<<<<<<") || *l == "=======" || l.starts_with(">>>>>>>"))
        .map(|(i, _)| i + 1)
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(
        marked,
        lines
            .iter()
            .map(|n| ("conflict-markers", Some(*n)))
            .collect::<Vec<_>>()
    );
    let draft = h.themes.draft(THEME).await.unwrap().unwrap();
    assert_eq!(
        draft.open_conflicts().unwrap().len(),
        1,
        "nothing was written: the conflict is still open"
    );

    // Markers in a file that is not conflicted are only lines.
    try_write(
        h,
        "single.html",
        &format!("{}=======\n", original("single.html")),
    )
    .await
    .expect("a file with no conflict takes any line");

    // The markers deleted: written, and the conflict resolved as edited.
    let settled = format!("{}{{# both #}}\n", original("home.html"));
    let written = try_write(h, "home.html", &settled).await.unwrap();
    assert_eq!(written.open_conflicts().unwrap(), Vec::new());
    assert_eq!(written.resolutions[0].choice, Choice::Edited);

    // A resolved conflict keeps its sides, and the rule with them.
    let again = try_write(h, "home.html", &proposal.text).await;
    assert!(
        matches!(&again, Err(StoredThemeError::InvalidInput { problems, .. }) if problems.len() == 3),
        "{again:?}"
    );

    // A delete is no marker: it settles the conflict with the file gone.
    let version = h.themes.draft(THEME).await.unwrap().unwrap().version;
    h.themes
        .write_files(
            &h.admin,
            THEME,
            version,
            &[FileChange::Delete {
                path: "home.html".to_owned(),
            }],
        )
        .await
        .expect("a delete holds no marker");
}

pub(super) async fn marker_lines_a_side_has_of_its_own_are_written(h: &Harness) {
    // Live's home.html documents git's markers: all three lines are its own.
    let ours = format!(
        "{}{{# <<<<<<< ours #}}\n<<<<<<< ours\n=======\n>>>>>>> theirs\n",
        original("home.html")
    );
    conflict_on_home(h, &ours).await;
    // Kept as live has it, and with the deploy's line added: the file's own marker lines
    // are no clash left.
    let merged = format!("{ours}{{# edit 1 #}}\n");
    let written = try_write(h, "home.html", &merged)
        .await
        .expect("the file's own marker lines are written");
    assert_eq!(written.open_conflicts().unwrap(), Vec::new());
    // A marker line no side has in that place is a clash left, and only that line is
    // listed: the file's own separator stays its own.
    let clashing = format!("{merged}=======\n");
    let last = clashing.lines().count();
    let refused = try_write(h, "home.html", &clashing).await;
    assert!(
        matches!(&refused, Err(StoredThemeError::InvalidInput { problems, .. })
            if problems.iter().map(|p| p.line).collect::<Vec<_>>() == [Some(last)]),
        "the added separator alone is listed: {refused:?}"
    );
}
