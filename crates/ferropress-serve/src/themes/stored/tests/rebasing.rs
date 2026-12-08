//! Rebasing the draft (`docs/design/theme-editing.md`, section 3.4, steps 4 and 5): a held
//! deploy brought into the draft and resolved file by file, a person's choice of this
//! server's older files, and the computed status each instance answers with.

use std::path::Path;

use super::super::{
    BootAction, FolderTheme, LineageStatus, LocalFiles, LocalThemes, RebaseOutcome, RebaseTarget,
    Resolution, StoredThemeError, Tree, scan_folders,
};
use super::folders::{changed, edit, hash, local, v1};
use super::*;
use crate::themes::files::ThemeFiles;

/// Boot v1, publish a live edit of `home.html`, and boot v2, which changes `home.html`
/// differently and `single.html`: the deploy waits on a conflict. Returns v2.
async fn held_conflict(h: &Harness) -> ThemeFiles {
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
    v2
}

fn paths(conflicts: &[super::super::FileConflict]) -> Vec<&str> {
    conflicts.iter().map(|c| c.path.as_str()).collect()
}

pub(super) async fn a_held_rebase_resolved_in_the_draft_publishes_onto_the_files(h: &Harness) {
    let v2 = held_conflict(h).await;
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(paths(&rebased.conflicts), ["home.html"]);
    assert_eq!(rebased.merged, ["single.html"]);
    assert_eq!(rebased.draft.from_base, hash(&v2));
    let refused = h
        .themes
        .publish(&h.admin, THEME, rebased.draft.version, "m", &h.site)
        .await;
    assert!(
        matches!(&refused, Err(StoredThemeError::InvalidInput { message, .. }) if message.contains("conflicts")),
        "{refused:?}"
    );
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
    assert_eq!(resolved.conflicts, None);
    let revision = h.publish_draft().await;
    assert_eq!(revision.base_hash, hash(&v2));
    assert_eq!(
        revision.tree,
        Tree::of_files(&v2),
        "their home.html, their single.html"
    );
    let state = h.state(THEME).await;
    assert_eq!(
        state.pending_rebase, None,
        "the publish sits on N and clears it"
    );
    let status = h.themes.status(THEME, &local(&v2)).await.unwrap().unwrap();
    assert_eq!(
        (status.lineage, status.local),
        (Some(LineageStatus::Current), Some(LocalFiles::Newest))
    );
}

pub(super) async fn the_drafts_own_changes_join_the_rebase(h: &Harness) {
    let v2 = held_conflict(h).await;
    h.draft_write("404.html", &edit("404.html", 1)).await;
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(paths(&rebased.conflicts), ["home.html"]);
    h.themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            rebased.draft.version,
            &[("home.html".to_owned(), Resolution::KeepOurs)],
        )
        .await
        .unwrap();
    let revision = h.publish_draft().await;
    let expected = changed(
        &v2,
        &[
            ("home.html", Some(&edit("home.html", 2))),
            ("404.html", Some(&edit("404.html", 1))),
        ],
    );
    assert_eq!(revision.tree, Tree::of_files(&expected));
    assert_eq!(h.state(THEME).await.pending_rebase, None);
}

pub(super) async fn writing_a_conflicted_file_resolves_it(h: &Harness) {
    held_conflict(h).await;
    h.themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let draft = h.draft_write("home.html", &edit("home.html", 3)).await;
    assert_eq!(draft.conflicts, None);
    // A path that never conflicted cannot be resolved.
    let refused = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            draft.version,
            &[("single.html".to_owned(), Resolution::KeepOurs)],
        )
        .await;
    assert!(
        matches!(refused, Err(StoredThemeError::InvalidInput { .. })),
        "{refused:?}"
    );
    // The written one can be resolved again from the sides the draft kept: ours is live's
    // edit.
    let kept = h
        .themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            draft.version,
            &[("home.html".to_owned(), Resolution::KeepOurs)],
        )
        .await
        .unwrap();
    assert_eq!(
        kept.tree.get("home.html"),
        Some(&super::super::TreeEntry::of(
            edit("home.html", 2).as_bytes()
        ))
    );
    h.publish_draft().await;
}

pub(super) async fn choosing_these_files_changes_nothing_shared_until_publish(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    h.boot(&v2, None).await;
    let state = h.state(THEME).await;
    let (on_v1, on_v2) = (local(&v1), local(&v2));
    let status = h.themes.status(THEME, &on_v1).await.unwrap().unwrap();
    assert_eq!(
        status.local,
        Some(LocalFiles::Older {
            base_hash: hash(&v1)
        })
    );
    // A request that reaches an instance with other files is refused.
    let elsewhere = h
        .themes
        .rebase_draft(
            &h.admin,
            THEME,
            RebaseTarget::Files {
                seen_base: &hash(&v1),
                local: &on_v2,
            },
        )
        .await;
    assert!(
        matches!(elsewhere, Err(StoredThemeError::Conflict(_))),
        "{elsewhere:?}"
    );
    let chosen = h
        .themes
        .rebase_draft(
            &h.admin,
            THEME,
            RebaseTarget::Files {
                seen_base: &hash(&v1),
                local: &on_v1,
            },
        )
        .await
        .unwrap();
    assert_eq!(chosen.draft.chosen_base, hash(&v1));
    assert_eq!(chosen.draft.newest_at_choice, hash(&v2));
    assert_eq!(chosen.draft.tree, Tree::of_files(&v1));
    assert_eq!(h.state(THEME).await, state, "nothing shared changed");
    assert_eq!(h.boot(&v1, None).await.action, BootAction::Older);
    assert_eq!(
        h.boot(&v2, None).await.action,
        BootAction::Rebased(RebaseOutcome::UpToDate)
    );
    assert_eq!(h.state(THEME).await, state, "restarts do nothing either");
    let revision = h.publish_draft().await;
    assert_eq!(revision.base_hash, hash(&v1));
    let state = h.state(THEME).await;
    assert_eq!(state.newest_base, hash(&v1), "the choice made v1 newest");
    assert_eq!(h.boot(&v2, None).await.action, BootAction::Older);
    let status = h.themes.status(THEME, &on_v1).await.unwrap().unwrap();
    assert_eq!(
        (status.lineage, status.local),
        (Some(LineageStatus::Current), Some(LocalFiles::Newest))
    );
}

pub(super) async fn a_gate_failure_holds_a_clean_merge_with_its_errors(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("404.html", &edit("404.html", 1)).await;
    // The new files drop the rows hook live has: a contract error.
    let home = super::folders::original("home.html");
    assert!(home.contains(" data-fp-rows>"), "the rows hook moved");
    let v2 = changed(
        &v1,
        &[("home.html", Some(&home.replace(" data-fp-rows>", ">")))],
    );
    let report = h.boot(&v2, None).await;
    let BootAction::Rebased(RebaseOutcome::Held(held)) = &report.action else {
        panic!("expected the merge to wait, got {report:?}");
    };
    assert!(held.conflicts().is_empty() && held.older_versions.is_empty());
    assert!(!held.rejected.is_empty());
    assert!(
        held.rejected
            .iter()
            .any(|p| p.message.contains("data-fp-rows")),
        "{held:?}"
    );
    let read = h.themes.pending_rebase(THEME).await.unwrap().unwrap();
    assert_eq!(
        read.rejected, held.rejected,
        "the errors are kept for the banner"
    );
    let state = h.state(THEME).await;
    assert_eq!(state.live, 2);
    // The next boot tries the gate again; refused for the same reasons, it records nothing.
    let again = h.boot(&v2, None).await;
    assert_eq!(
        again.action,
        BootAction::Rebased(RebaseOutcome::AlreadyPending)
    );
    assert_eq!(h.state(THEME).await, state);
}

pub(super) async fn a_second_rebase_measures_the_draft_from_where_it_sits(h: &Harness) {
    let v1 = v1();
    held_conflict(h).await;
    let first = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    let first_single = changed(&v1, &[("single.html", Some(&edit("single.html", 1)))]);
    assert_eq!(
        first.draft.tree.get("single.html"),
        Tree::of_files(&first_single).get("single.html"),
        "the first deploy's single.html"
    );
    h.themes
        .resolve_conflicts(
            &h.admin,
            THEME,
            first.draft.version,
            &[("home.html".to_owned(), Resolution::TakeTheirs)],
        )
        .await
        .unwrap();
    // A later deploy takes single.html back to the original and changes home.html again.
    let v3 = changed(&v1, &[("home.html", Some(&edit("home.html", 3)))]);
    let report = h.boot(&v3, None).await;
    assert!(
        matches!(report.action, BootAction::Rebased(RebaseOutcome::Held(_))),
        "{report:?}"
    );
    let second = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(
        second.draft.tree.get("single.html"),
        Tree::of_files(&v1).get("single.html"),
        "the first rebase's files are not the person's edits: the newer deploy wins"
    );
    assert_eq!(
        paths(&second.conflicts),
        ["home.html"],
        "home.html, settled on the first deploy's version, meets the second's"
    );
    assert_eq!(second.draft.from_base, hash(&v3));
}

pub(super) async fn leaving_a_choice_of_files_drops_their_versions(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let v2 = changed(&v1, &[("home.html", Some(&edit("home.html", 1)))]);
    h.boot(&v2, None).await;
    let on_v1 = local(&v1);
    let target = RebaseTarget::Files {
        seen_base: &hash(&v1),
        local: &on_v1,
    };
    h.themes
        .rebase_draft(&h.admin, THEME, target)
        .await
        .unwrap();
    let back = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(
        back.draft.tree,
        Tree::of_files(&v2),
        "live again, not v1's files"
    );
    assert_eq!(back.draft.chosen_base, "");
    assert_eq!(back.draft.from_base, hash(&v2));
}

/// Write `files` into `dir`.
fn write_folder(dir: &Path, files: &ThemeFiles) {
    for path in files.paths() {
        let target = dir.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, files.get(path).unwrap()).unwrap();
    }
}

/// The fixture theme with its manifest id set to `id`.
fn with_id(files: &ThemeFiles, id: &str) -> ThemeFiles {
    let manifest = String::from_utf8(files.get("theme.toml").unwrap().to_vec()).unwrap();
    let manifest = manifest.replacen(&format!("id = \"{THEME}\""), &format!("id = \"{id}\""), 1);
    changed(files, &[("theme.toml", Some(&manifest))])
}

pub(super) async fn status_reports_what_this_instance_has(h: &Harness) {
    let dir = tempfile::tempdir().unwrap();
    let v1 = v1();
    write_folder(&dir.path().join(THEME), &v1);
    // A second folder with the same id: the first, in folder order, wins.
    write_folder(
        &dir.path().join("zz-copy"),
        &changed(&v1, &[("404.html", None)]),
    );
    let broken = with_id(&v1, "broken");
    let good_broken = FolderTheme {
        theme_id: "broken".to_owned(),
        name: "Broken".to_owned(),
        dir: dir.path().join("broken"),
        files: broken.clone(),
    };
    h.themes
        .check_base(&good_broken, None, &h.site)
        .await
        .unwrap();
    write_folder(
        &dir.path().join("broken"),
        &changed(&broken, &[("base.html", Some("{% if %}"))]),
    );
    let scan = scan_folders(dir.path());
    let loaded: Vec<&str> = scan.loaded.iter().map(|f| f.theme_id.as_str()).collect();
    assert_eq!(loaded, [THEME]);
    assert_eq!(scan.loaded[0].dir, dir.path().join(THEME));
    assert_eq!(scan.failed.len(), 1);
    assert_eq!(scan.failed[0].theme_id.as_deref(), Some("broken"));
    let reports = h.themes.check_bases(&scan, None, &h.site).await;
    assert_eq!(reports.len(), 1);
    assert!(matches!(reports[0].1, Ok(ref r) if matches!(r.action, BootAction::Created(_))));
    let here = LocalThemes::from_scan(&scan);
    let status = |theme: &'static str, local: LocalThemes| async move {
        h.themes.status(theme, &local).await.unwrap()
    };
    let bold = status(THEME, here.clone()).await.unwrap();
    assert_eq!(
        (bold.lineage, bold.local, bold.customized),
        (
            Some(LineageStatus::Current),
            Some(LocalFiles::Newest),
            false
        )
    );
    let missing = status(THEME, LocalThemes::default()).await.unwrap();
    assert_eq!(missing.local, Some(LocalFiles::Missing));
    let failing = status("broken", here.clone()).await.unwrap();
    assert!(
        matches!(failing.local, Some(LocalFiles::FailsToLoad { ref error }) if !error.is_empty()),
        "{failing:?}"
    );
    assert_eq!(
        failing.lineage,
        Some(LineageStatus::Current),
        "the live revision keeps serving"
    );
    assert_eq!(status("nope", here).await, None);
}

pub(super) async fn a_conflict_the_files_no_longer_raise_is_dropped(h: &Harness) {
    let v1 = v1();
    held_conflict(h).await;
    let first = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(paths(&first.conflicts), ["home.html"]);
    // A later deploy leaves home.html as it was: the live edit no longer conflicts, and the
    // merge (only single.html changes) goes live on its own.
    let v3 = changed(&v1, &[("single.html", Some(&edit("single.html", 3)))]);
    let report = h.boot(&v3, None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "{report:?}"
    );
    let second = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert!(
        second.conflicts.is_empty(),
        "the first deploy's conflict is gone: {:?}",
        second.conflicts
    );
    let live = h.state(THEME).await.live;
    let live = h.themes.revision(THEME, live).await.unwrap();
    assert_eq!(second.draft.tree, live.tree, "the draft is live again");
}

/// The fixture's `home.html` with an addition that fails to render while the theme option
/// `home_full_posts` is 7 (see [`gate_failing`]).
fn gate_sensitive_home() -> String {
    format!(
        "{}{{% if theme_settings.home_full_posts == 7 %}}{{{{ no_such_function() }}}}{{% endif %}}\n",
        super::folders::original("home.html")
    )
}

/// Boot `files` on a site whose `home_full_posts` option is 7, so that the validation gate
/// alone holds a merge that changes `home.html` to [`gate_sensitive_home`].
async fn gate_failing(h: &Harness, files: &ThemeFiles) {
    let mut site = h.site.clone();
    site.theme_values.insert(
        format!("theme.{THEME}.home_full_posts"),
        serde_json::json!(7),
    );
    let held = h
        .themes
        .check_base(&super::folders::folder(files), None, &site)
        .await
        .unwrap();
    let BootAction::Rebased(RebaseOutcome::Held(held)) = &held.action else {
        panic!("expected the gate to hold it, got {held:?}");
    };
    assert!(held.conflicts().is_empty() && !held.rejected.is_empty());
}

pub(super) async fn a_hold_the_gate_alone_caused_publishes_once_the_gate_passes(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("404.html", &edit("404.html", 1)).await;
    let v2 = changed(&v1, &[("home.html", Some(&gate_sensitive_home()))]);
    gate_failing(h, &v2).await;
    // The option changes; the next boot's gate passes and the merge goes live.
    let report = h.boot(&v2, None).await;
    let BootAction::Rebased(RebaseOutcome::Published { revision, .. }) = &report.action else {
        panic!("expected the retried merge to go live, got {report:?}");
    };
    assert_eq!(revision.base_hash, hash(&v2));
    assert_eq!(h.state(THEME).await.pending_rebase, None);
}

/// Boot v1, publish a live edit of `404.html` (so that new files are merged and gated), edit
/// `home.html` in the draft, and hold v2, which changes `home.html` too, on the gate alone;
/// rebase the draft onto it. Returns v2 and the draft's tree as edited.
async fn draft_conflicting_with_a_pending_deploy(h: &Harness) -> (ThemeFiles, Tree) {
    let v1 = v1();
    h.boot(&v1, None).await;
    h.publish_edit("404.html", &edit("404.html", 1)).await;
    let draft = h.draft_write("home.html", &edit("home.html", 2)).await;
    let v2 = changed(&v1, &[("home.html", Some(&gate_sensitive_home()))]);
    gate_failing(h, &v2).await;
    let first = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(paths(&first.conflicts), ["home.html"]);
    assert_eq!(
        first.conflicts[0].theirs.as_ref(),
        Tree::of_files(&v2).get("home.html")
    );
    (v2, draft.tree)
}

pub(super) async fn an_unresolved_conflict_stands_when_its_files_go_live(h: &Harness) {
    let (v2, edited) = draft_conflicting_with_a_pending_deploy(h).await;
    // The gate passes now: v2 goes live with its home.html, which the draft never accepted.
    let report = h.boot(&v2, None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "{report:?}"
    );
    let second = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(
        paths(&second.conflicts),
        ["home.html"],
        "the draft's home.html must not silently override the files' version now live"
    );
    assert_eq!(
        second.conflicts[0].theirs.as_ref(),
        Tree::of_files(&v2).get("home.html")
    );
    assert_eq!(
        second.conflicts[0].base.as_ref(),
        Tree::of_files(&v1()).get("home.html"),
        "the conflict is still measured from the version both sides started at"
    );
    assert_eq!(
        second.draft.tree.get("home.html"),
        edited.get("home.html"),
        "the draft keeps its version until the conflict is resolved"
    );
    let refused = h
        .themes
        .publish(&h.admin, THEME, second.draft.version, "m", &h.site)
        .await;
    assert!(
        matches!(&refused, Err(StoredThemeError::InvalidInput { message, .. }) if message.contains("conflicts")),
        "{refused:?}"
    );
}

pub(super) async fn a_conflict_whose_files_go_back_keeps_the_drafts_edit(h: &Harness) {
    let v1 = v1();
    let (_, edited) = draft_conflicting_with_a_pending_deploy(h).await;
    // A later deploy leaves home.html as the draft found it and goes live on its own.
    let v3 = changed(&v1, &[("single.html", Some(&edit("single.html", 3)))]);
    let report = h.boot(&v3, None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "{report:?}"
    );
    let second = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert!(
        second.conflicts.is_empty(),
        "the files no longer change home.html: {:?}",
        second.conflicts
    );
    let expected = changed(
        &v3,
        &[
            ("home.html", Some(&edit("home.html", 2))),
            ("404.html", Some(&edit("404.html", 1))),
        ],
    );
    assert_eq!(second.draft.tree, Tree::of_files(&expected));
    assert_eq!(second.draft.tree.get("home.html"), edited.get("home.html"));
    h.publish_draft().await;
}
