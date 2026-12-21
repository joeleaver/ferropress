//! The per-theme limits on every path that stores a merged tree: a draft rebase, an
//! `edits_only` revert and a deploy's rebase each merge two sides that are within the limits
//! on their own, and together may not be (each side adds 20 page templates, and a theme may
//! hold at most 32). None of them may store a tree that would not read back.

use std::collections::BTreeMap;

use super::super::blobs::load_tree;
use super::super::{
    BootAction, FileChange, RebaseOutcome, RebaseTarget, RevertMode, RevertRequest, RevisionMeta,
    Source, StoredThemeError, Tree, sha256_hex,
};
use super::bases::{boot_first, commit, commit_bytes, record_newest};
use super::folders::{hash, v1};
use super::*;
use crate::page_templates::MAX_PAGE_TEMPLATES;
use crate::themes::files::{ThemeFiles, is_page_template_file};

/// How many page templates each side adds: within the limit alone, past it together.
const EACH: usize = 20;

/// The name of `prefix`'s `i`th page template file.
fn template(prefix: &str, i: usize) -> String {
    format!("page-{prefix}-{i}.html")
}

/// The body of page template `path` (any UTF-8 text: nothing here renders it).
fn body(path: &str) -> String {
    format!("{{# {path} #}}<p>{path}</p>\n")
}

/// `files` with [`EACH`] page templates `page-<prefix>-<i>.html` added.
fn with_templates(files: &ThemeFiles, prefix: &str) -> ThemeFiles {
    let mut map = files.clone().into_map();
    for i in 0..EACH {
        let path = template(prefix, i);
        map.insert(path.clone(), body(&path).into_bytes());
    }
    ThemeFiles::new(map).expect("a tree within the limits")
}

/// Every file of `files` by SHA-256, as a commit that brings them stores them.
fn bytes_of(files: &ThemeFiles) -> BTreeMap<String, Vec<u8>> {
    files
        .paths()
        .map(|p| {
            let bytes = files.get(p).unwrap().to_vec();
            (sha256_hex(&bytes), bytes)
        })
        .collect()
}

/// How many page template files `tree` holds.
fn page_templates(tree: &Tree) -> usize {
    tree.iter()
        .filter(|(p, _)| is_page_template_file(p))
        .count()
}

/// Whether `result` is the `invalid_input` for breaking the page template count, its
/// message containing `says`.
fn past_the_count<T: std::fmt::Debug>(result: &Result<T, StoredThemeError>, says: &str) -> bool {
    matches!(
        result,
        Err(StoredThemeError::InvalidInput { message, problems, .. })
            if message.contains(says)
                && problems.iter().any(|p| p.check == "page-template-count")
    )
}

pub(super) async fn a_draft_rebase_past_the_page_template_limit_is_refused(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    let own: Vec<FileChange> = (0..EACH)
        .map(|i| write(&template("draft", i), &body(&template("draft", i))))
        .collect();
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &own)
        .await
        .unwrap();
    // The live theme is unedited, so the deploy goes live at once; the draft is now behind.
    let report = h.boot(&with_templates(&v1, "deploy"), None).await;
    assert!(
        matches!(
            report.action,
            BootAction::Rebased(RebaseOutcome::Published { .. })
        ),
        "{report:?}"
    );

    let refused = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await;
    assert!(
        past_the_count(&refused, "rebasing the draft"),
        "{refused:?}"
    );
    let kept = h.themes.draft(THEME).await.unwrap().expect("the draft");
    assert_eq!(
        kept.version, draft.version,
        "the refused rebase changed nothing"
    );
    assert_eq!(kept.tree, draft.tree);

    // Deleting enough of the draft's own templates lets it rebase, onto exactly the limit
    // (the example theme's own page templates count too).
    let own_templates = v1.paths().filter(|p| is_page_template_file(p)).count();
    let removed: Vec<FileChange> = (0..own_templates + EACH + EACH - MAX_PAGE_TEMPLATES)
        .map(|i| FileChange::Delete {
            path: template("draft", i),
        })
        .collect();
    h.themes
        .write_files(&h.admin, THEME, kept.version, &removed)
        .await
        .unwrap();
    let rebased = h
        .themes
        .rebase_draft(&h.admin, THEME, RebaseTarget::Live)
        .await
        .unwrap();
    assert_eq!(page_templates(&rebased.draft.tree), MAX_PAGE_TEMPLATES);
    load_tree(h.blobs.as_ref(), &rebased.draft.tree)
        .await
        .expect("the rebased draft reads back");
}

/// [`THEME`]'s history for the revert scenarios: r1 deploy (A), r2 adding [`EACH`] page
/// templates of its own (A), then base B, which adds [`EACH`] others, and r3 deploying it.
async fn own_and_newer_templates(h: &Harness) {
    let a_files = theme_files(THEME);
    let a = boot_first(h, THEME, &a_files).await;
    let r2 = with_templates(&a_files, "own");
    let meta = RevisionMeta::by(&h.admin, Source::Admin, &a, "r2's own templates");
    commit_bytes(h, THEME, Tree::of_files(&r2), meta, &bytes_of(&r2)).await;
    let b_files = with_templates(&a_files, "newer");
    let b = record_newest(h, THEME, &b_files).await;
    commit(
        h,
        THEME,
        Tree::of_files(&b_files),
        RevisionMeta::system(Source::Deploy, &b, "deploy B"),
    )
    .await;
}

pub(super) async fn an_edits_only_revert_past_the_page_template_limit_is_refused(h: &Harness) {
    own_and_newer_templates(h).await;
    for into_draft in [false, true] {
        let request = RevertRequest {
            to: 2,
            mode: Some(RevertMode::EditsOnly),
            message: "",
            into_draft,
        };
        let refused = h.themes.revert(&h.admin, THEME, request, &h.site).await;
        assert!(
            past_the_count(&refused, "reverting bold to r2"),
            "into_draft {into_draft}: {refused:?}"
        );
    }
    assert_eq!(h.state(THEME).await.head, 3, "nothing published");
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        None,
        "no draft opened"
    );
}

pub(super) async fn a_clean_deploy_merge_past_the_page_template_limit_holds(h: &Harness) {
    let v1 = v1();
    h.boot(&v1, None).await;
    // A live edit adding templates, committed past the gate (as a merged deploy would be).
    let edited = with_templates(&v1, "live");
    let meta = RevisionMeta::by(&h.admin, Source::Admin, &hash(&v1), "live templates");
    commit_bytes(h, THEME, Tree::of_files(&edited), meta, &bytes_of(&edited)).await;

    let report = h.boot(&with_templates(&v1, "deploy"), None).await;
    let BootAction::Rebased(RebaseOutcome::Held(pending)) = report.action else {
        panic!("a merge past the limits holds: {report:?}")
    };
    assert!(pending.merge.is_clean(), "no file conflicts");
    assert!(
        pending
            .rejected
            .iter()
            .any(|p| p.check == "page-template-count"),
        "{:?}",
        pending.rejected
    );
    let state = h.state(THEME).await;
    assert_eq!(state.live, 2, "the live revision keeps serving");
    assert!(state.pending_rebase.is_some());
}
