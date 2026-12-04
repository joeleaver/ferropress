//! Reverting (history section 11.4): the r36 → "revert to r32" → r37 example, the gate,
//! the draft, and a revert across file bases in both modes.

use ferropress_core::theme_audit::ThemeAction;

use std::collections::BTreeMap;

use super::super::{
    At, RevertMode, RevertRequest, Reverted, RevisionMeta, Source, StoredThemeError, TreeEntry,
    sha256_hex,
};
use super::bases::*;
use super::*;

fn to(n: u64) -> RevertRequest<'static> {
    RevertRequest {
        to: n,
        mode: None,
        message: "",
        into_draft: false,
    }
}

fn published(r: Reverted) -> super::super::Revision {
    match r {
        Reverted::Published(p) => p.revision,
        other => panic!("expected a published revert, got {other:?}"),
    }
}

pub(super) async fn revert_to_r32_from_r36_publishes_r37(h: &Harness) {
    h.start(THEME).await;
    for n in 2..=36 {
        h.publish_css(&format!("v{n} {{}}"), &h.admin).await;
    }
    let r32 = h.themes.revision(THEME, 32).await.unwrap();
    let r37 = published(
        h.themes
            .revert(&h.agent, THEME, to(32), &h.site)
            .await
            .unwrap(),
    );
    assert_eq!((r37.number, r37.parent), (37, 36));
    assert_eq!(r37.source, Source::Revert);
    assert_eq!(
        (r37.reverted_to, r37.revert_mode),
        (32, Some(RevertMode::Exact))
    );
    assert_eq!(r37.message, "Reverted to r32");
    assert_eq!(r37.tree, r32.tree, "r37 is r32's content");
    assert_eq!(r37.base_hash, r32.base_hash);
    assert_eq!(r37.changes.modified, [CSS], "against its parent r36");
    assert_eq!(r37.via_token, format!("{TOKEN_ID}:{TOKEN_HINT}"));
    let state = h.state(THEME).await;
    assert_eq!((state.head, state.live), (37, 37));
    // History is never rewritten: 33 to 36 are all still there.
    for n in 33..=36 {
        let kept = h.themes.revision(THEME, n).await.unwrap();
        assert_eq!(kept.number, n);
    }
    let css = h.themes.read_file(THEME, At::Live, CSS).await.unwrap();
    assert_eq!(css.bytes, b"v32 {}");
    // Reverting to 36 later works the same way.
    let r38 = published(
        h.themes
            .revert(&h.admin, THEME, to(36), &h.site)
            .await
            .unwrap(),
    );
    assert_eq!((r38.number, r38.parent, r38.reverted_to), (38, 37, 36));
    assert_eq!(r38.source, Source::Revert);
    // The revert is in the audit trail, tied to its revision.
    let rows = audit_rows(h, THEME).await;
    assert!(
        rows.iter()
            .any(|r| r.action == Some(ThemeAction::Revert) && r.revision == 37)
    );
}

pub(super) async fn a_revert_with_a_message_keeps_it(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("a {}", &h.admin).await;
    let mut request = to(1);
    request.message = "back to the shipped colours";
    let r3 = published(
        h.themes
            .revert(&h.admin, THEME, request, &h.site)
            .await
            .unwrap(),
    );
    assert_eq!(r3.message, "back to the shipped colours");
}

pub(super) async fn reverting_to_what_is_live_is_refused(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("a {}", &h.admin).await;
    h.publish_css("body { color: black; }\n", &h.admin).await;
    // r3 has r1's files again: reverting to r1 (or r3) changes nothing.
    for n in [1, 3] {
        let refused = h.themes.revert(&h.admin, THEME, to(n), &h.site).await;
        assert!(
            matches!(refused, Err(StoredThemeError::InvalidInput { .. })),
            "r{n}: {refused:?}"
        );
    }
    assert_eq!(h.state(THEME).await.head, 3, "nothing was written");
    let mut into = to(1);
    into.into_draft = true;
    let refused = h.themes.revert(&h.admin, THEME, into, &h.site).await;
    assert!(
        matches!(refused, Err(StoredThemeError::InvalidInput { .. })),
        "into the draft too: {refused:?}"
    );
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        None,
        "no draft opened"
    );
    let missing = h.themes.revert(&h.admin, THEME, to(9), &h.site).await;
    assert!(matches!(missing, Err(StoredThemeError::NotFound(_))));
}

/// A `single.html` that does not compile (line 3).
const BROKEN_SINGLE: &str =
    "{% extends \"base.html\" %}\n{% block main %}\n{% if %}\n{% endblock %}\n";

pub(super) async fn a_revert_goes_through_the_gate(h: &Harness) {
    // r2 is a deploy whose single.html does not compile (a deploy is not gated), and r3
    // fixed it.
    let a = boot_first(h, THEME, &a_files(THEME)).await;
    let mut broken = h.themes.revision(THEME, 1).await.unwrap().tree;
    let bad = BROKEN_SINGLE.as_bytes();
    broken.insert("single.html".to_owned(), TreeEntry::of(bad));
    let bytes = BTreeMap::from([(sha256_hex(bad), bad.to_vec())]);
    let deploy = RevisionMeta::system(Source::Deploy, &a, "a deploy");
    commit_bytes(h, THEME, broken, deploy, &bytes).await;
    publish_file(h, THEME, "single.html", &edited(THEME, "single.html", 3)).await;

    let refused = h.themes.revert(&h.admin, THEME, to(2), &h.site).await;
    let report = match refused {
        Err(err @ StoredThemeError::Rejected { .. }) => {
            assert_eq!(err.code(), "invalid_input");
            let StoredThemeError::Rejected { report, .. } = err else {
                unreachable!()
            };
            report
        }
        other => panic!("expected the gate's refusal, got {other:?}"),
    };
    let (_, issue) = report.errors().next().expect("an error");
    assert_eq!(
        (issue.path.as_deref(), issue.line),
        (Some("single.html"), Some(3)),
        "{issue}"
    );
    assert_eq!(
        h.state(THEME).await.head,
        3,
        "a refused revert writes nothing"
    );

    // It can be brought into the draft to fix, and its publish records the revert.
    let mut request = to(2);
    request.into_draft = true;
    let Reverted::IntoDraft { draft, conflicts } = h
        .themes
        .revert(&h.admin, THEME, request, &h.site)
        .await
        .unwrap()
    else {
        panic!("into_draft puts the revert in the draft")
    };
    assert!(conflicts.is_empty());
    assert_eq!(draft.tree, h.themes.revision(THEME, 2).await.unwrap().tree);
    let fixed = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            draft.version,
            &[write("single.html", &edited(THEME, "single.html", 4))],
        )
        .await
        .unwrap();
    let r4 = h
        .themes
        .publish(&h.admin, THEME, fixed.version, "", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!((r4.source, r4.reverted_to), (Source::Revert, 2));
    assert_eq!(r4.message, "Reverted to r2");
    // A revert the gate passes returns its report.
    let Reverted::Published(p) = h
        .themes
        .revert(&h.admin, THEME, to(1), &h.site)
        .await
        .unwrap()
    else {
        panic!("published")
    };
    assert!(p.report.passed());
    assert_eq!(p.revision.number, 5);
}

pub(super) async fn a_revert_leaves_an_open_draft_alone(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("a {}", &h.admin).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write("home.html", "h")])
        .await
        .unwrap();
    published(
        h.themes
            .revert(&h.admin, THEME, to(1), &h.site)
            .await
            .unwrap(),
    );
    let kept = h
        .themes
        .draft(THEME)
        .await
        .unwrap()
        .expect("the draft is kept");
    assert_eq!(kept, draft);
    // Its publish now waits for a rebase, as after any other publish.
    let stale = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await;
    assert!(matches!(stale, Err(StoredThemeError::Conflict(_))));
    // A revert into the draft is refused while one exists, naming its version.
    let mut request = to(2);
    request.into_draft = true;
    match h.themes.revert(&h.admin, THEME, request, &h.site).await {
        Err(StoredThemeError::Conflict(m)) => {
            assert!(m.contains("version 1"), "{m}");
            assert!(m.contains("revert of bold to r2"), "names the revert: {m}");
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/// Section 11.4's cross-base cases, on a theme whose files moved from base A to base B
/// after r2: r1 deploy (A), r2 admin edit (A), r3 deploy (B, merged), r4 admin edit (B).
pub(super) async fn a_revert_across_bases_refuses_without_a_mode(h: &Harness) {
    let bases = two_bases(h).await;
    let refused = h.themes.revert(&h.agent, THEME, to(2), &h.site).await;
    match refused {
        Err(StoredThemeError::InvalidInput { message, field, .. }) => {
            assert_eq!(field.as_deref(), Some("mode"));
            assert!(
                message.contains(&bases.a[..12]),
                "names r2's base: {message}"
            );
            assert!(
                message.contains(&bases.b[..12]),
                "names the newest: {message}"
            );
            assert!(
                message.contains("r3"),
                "names the revision that moved it: {message}"
            );
        }
        other => panic!("expected invalid_input, got {other:?}"),
    }
    assert_eq!(h.state(THEME).await.head, 4);
    // Reverting to r3 (already on the newest base) needs no mode.
    let r5 = published(
        h.themes
            .revert(&h.agent, THEME, to(3), &h.site)
            .await
            .unwrap(),
    );
    assert_eq!(r5.revert_mode, Some(RevertMode::Exact));
}

pub(super) async fn edits_only_keeps_the_deploys_files(h: &Harness) {
    let bases = two_bases(h).await;
    let mut request = to(2);
    request.mode = Some(RevertMode::EditsOnly);
    let r5 = published(
        h.themes
            .revert(&h.admin, THEME, request, &h.site)
            .await
            .unwrap(),
    );
    assert_eq!((r5.number, r5.parent, r5.reverted_to), (5, 4, 2));
    assert_eq!(r5.revert_mode, Some(RevertMode::EditsOnly));
    assert_eq!(r5.base_hash, bases.b, "it sits on the newest files");
    let file = |p: &'static str| async move {
        h.themes
            .read_file(THEME, At::Live, p)
            .await
            .map(|f| f.bytes)
    };
    assert_eq!(
        file(CSS).await.unwrap(),
        b"r2's edit {}",
        "r2's own edit is back"
    );
    assert_eq!(
        file("base.html").await.unwrap(),
        b_base_html(THEME),
        "the deploy's file stays"
    );
    assert_eq!(
        file(B_ADDED).await.unwrap(),
        b"added by B",
        "the deploy's new file stays"
    );
    let state = h.state(THEME).await;
    assert_eq!(state.newest_base, bases.b);
    assert_eq!(state.pending_rebase, None);
}

pub(super) async fn edits_only_conflicts_go_into_the_draft(h: &Harness) {
    // r2's own edit and base B both change base.html.
    let (theme, b) = conflicting_bases(h).await;
    let mut request = to(2);
    request.mode = Some(RevertMode::EditsOnly);
    let Reverted::IntoDraft { draft, conflicts } = h
        .themes
        .revert(&h.admin, theme, request, &h.site)
        .await
        .unwrap()
    else {
        panic!("a conflicted edits_only revert goes into the draft")
    };
    let paths: Vec<&str> = conflicts.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["base.html"]);
    assert_eq!(
        draft.revert.map(|r| (r.to, r.mode)),
        Some((2, RevertMode::EditsOnly))
    );
    assert!(draft.has_conflicts());
    assert_eq!(draft.from_base, b);
    assert_eq!(h.state(theme).await.head, 4, "nothing published");
    let refused = h
        .themes
        .publish(&h.admin, theme, draft.version, "", &h.site)
        .await;
    assert!(
        matches!(refused, Err(StoredThemeError::InvalidInput { .. })),
        "it publishes only once resolved: {refused:?}"
    );
    let rows = audit_rows(h, theme).await;
    assert!(
        rows.iter()
            .any(|r| r.action == Some(ThemeAction::Revert) && r.draft == draft.id.0)
    );
    // Resetting the conflicted file takes the newest base's version and resolves it.
    let reset = h
        .themes
        .reset_files(
            &h.admin,
            theme,
            draft.version,
            Some(&["base.html".to_owned()]),
        )
        .await
        .unwrap();
    assert!(!reset.has_conflicts());
    let r5 = h
        .themes
        .publish(&h.admin, theme, reset.version, "", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!((r5.source, r5.reverted_to), (Source::Revert, 2));
    assert_eq!(r5.base_hash, b);
}
pub(super) async fn exact_brings_back_the_older_files_and_makes_their_base_newest(h: &Harness) {
    let bases = two_bases(h).await;
    // A deploy onto a third base is pending: the exact revert must clear it.
    h.patch_state(
        THEME,
        ferropress_core::value::FieldMap::from([(
            "pending_rebase".to_owned(),
            ferropress_core::value::Value::Json(
                serde_json::json!({ "from_base": bases.b, "onto": bases.b }),
            ),
        )]),
    )
    .await;
    let before = h.state(THEME).await;
    let mut request = to(2);
    request.mode = Some(RevertMode::Exact);
    let r2 = h.themes.revision(THEME, 2).await.unwrap();
    let r5 = published(
        h.themes
            .revert(&h.admin, THEME, request, &h.site)
            .await
            .unwrap(),
    );
    assert_eq!(r5.revert_mode, Some(RevertMode::Exact));
    assert_eq!(r5.tree, r2.tree, "exactly r2, older files included");
    assert_eq!(r5.base_hash, bases.a);
    let state = h.state(THEME).await;
    assert_eq!(state.newest_base, bases.a, "r2's base is the newest again");
    assert_eq!(state.pending_rebase, None);
    assert!(
        state.newest_built_at.is_some_and(|t| t >= r5.created_at),
        "the choice's time is the newest's stamp"
    );
    assert_ne!(before.newest_base, state.newest_base);
    let a = h.themes.base(&bases.a).await.unwrap().unwrap();
    assert!(a.newest_since.is_some_and(|t| t >= r5.created_at));
}

pub(super) async fn an_exact_revert_waits_as_older_on_the_newer_image(h: &Harness) {
    let bases = two_bases(h).await;
    let mut request = to(2);
    request.mode = Some(RevertMode::Exact);
    published(
        h.themes
            .revert(&h.admin, THEME, request, &h.site)
            .await
            .unwrap(),
    );
    let before = h.state(THEME).await;
    // The newer image (folder B) restarts: its files are no longer the newest base, so it
    // changes nothing shared and reports them as older (section 3.4, step 5).
    let action = boot_folder(h, b_files(THEME)).await;
    assert!(
        matches!(action, super::super::BootAction::Older),
        "{action:?}"
    );
    assert_eq!(h.state(THEME).await, before, "the revert holds");
    assert_ne!(bases.a, bases.b);
}

pub(super) async fn an_exact_revert_into_the_draft_publishes_onto_its_base(h: &Harness) {
    let bases = two_bases(h).await;
    let mut request = to(2);
    request.mode = Some(RevertMode::Exact);
    request.into_draft = true;
    let Reverted::IntoDraft { draft, .. } = h
        .themes
        .revert(&h.admin, THEME, request, &h.site)
        .await
        .unwrap()
    else {
        panic!("into the draft")
    };
    assert_eq!(draft.chosen_base, bases.a);
    assert_eq!(draft.newest_at_choice, bases.b);
    let r5 = h
        .themes
        .publish(&h.admin, THEME, draft.version, "", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!((r5.source, r5.reverted_to), (Source::Revert, 2));
    assert_eq!(r5.revert_mode, Some(RevertMode::Exact));
    assert_eq!(r5.base_hash, bases.a);
    assert_eq!(h.state(THEME).await.newest_base, bases.a);
}

/// A deploy of newer files whose rebase is still pending moves the newest base without
/// a revision: reverting to a revision on the older base needs a mode, and says why.
pub(super) async fn a_pending_deploy_also_needs_a_mode(h: &Harness) {
    let a = boot_first(h, THEME, &a_files(THEME)).await;
    h.publish_css("r2 {}", &h.admin).await;
    let b = record_newest(h, THEME, &b_files(THEME)).await;
    match h.themes.revert(&h.admin, THEME, to(1), &h.site).await {
        Err(StoredThemeError::InvalidInput { message, field, .. }) => {
            assert_eq!(field.as_deref(), Some("mode"));
            assert!(message.contains("rebase is still pending"), "{message}");
            assert!(
                message.contains(&a[..12]) && message.contains(&b[..12]),
                "{message}"
            );
        }
        other => panic!("expected invalid_input, got {other:?}"),
    }
}

/// An edits_only revert whose only edit conflicts, onto a live revision that already
/// carries that edit: the merged tree equals live's, but the conflict still goes into the
/// draft for the person instead of being refused as "nothing to revert".
pub(super) async fn a_conflicted_revert_equal_to_live_goes_into_the_draft(h: &Harness) {
    let (theme, b) = conflicting_bases(h).await;
    let edits_only = || {
        let mut request = to(2);
        request.mode = Some(RevertMode::EditsOnly);
        request
    };
    // The first revert conflicts on base.html; keeping r2's version and publishing makes
    // r5, which is r2's edit on B's files.
    let Reverted::IntoDraft { draft, .. } = h
        .themes
        .revert(&h.admin, theme, edits_only(), &h.site)
        .await
        .unwrap()
    else {
        panic!("into the draft")
    };
    let kept = h
        .themes
        .write_files(
            &h.admin,
            theme,
            draft.version,
            &[write("base.html", &edited(theme, "base.html", 2))],
        )
        .await
        .unwrap();
    assert!(!kept.has_conflicts());
    let r5 = h
        .themes
        .publish(&h.admin, theme, kept.version, "", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!(r5.base_hash, b);
    // Reverting to r2 the same way again: the result is r5's tree, still in conflict.
    let Reverted::IntoDraft { draft, conflicts } = h
        .themes
        .revert(&h.admin, theme, edits_only(), &h.site)
        .await
        .unwrap()
    else {
        panic!("the conflict goes into the draft")
    };
    assert_eq!(draft.tree, r5.tree, "the merged tree equals live's");
    let paths: Vec<&str> = conflicts.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["base.html"]);
}
