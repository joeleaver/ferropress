//! Diffs between any two states of a theme, a file as of a revision, and reset to the base.

use std::collections::BTreeMap;

use ferropress_core::theme_audit::ThemeAction;

use super::super::tree::TreeEntry;
use super::super::{
    At, FileChange, FileDiffBody, FileStatus, RevisionMeta, Side, Source, StoredThemeError,
};
use super::bases::*;
use super::*;
use crate::themes::files::ThemeFiles;

/// A stylesheet the drafts add.
const EXTRA: &str = "assets/css/extra.css";
/// The fixture theme's second copy of the stylesheet.
const COPY: &str = "assets/css/copy.css";

fn delete(path: &str) -> FileChange {
    FileChange::Delete {
        path: path.to_owned(),
    }
}

pub(super) async fn a_diff_lists_added_removed_and_changed_files(h: &Harness) {
    boot_first(h, THEME, &a_files(THEME)).await;
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            0,
            &[
                write(CSS, "body { color: red; }\n"),
                write(EXTRA, "a {}\n"),
                delete(COPY),
            ],
        )
        .await
        .unwrap();
    h.themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await
        .unwrap();

    let diff = h
        .themes
        .diff(
            THEME,
            Side::Tree(At::Revision(1)),
            Side::Tree(At::Revision(2)),
        )
        .await
        .unwrap();
    let listed: Vec<(&str, FileStatus)> = diff
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status))
        .collect();
    assert_eq!(
        listed,
        [
            (COPY, FileStatus::Deleted),
            (EXTRA, FileStatus::Added),
            (CSS, FileStatus::Modified),
        ],
        "every changed path, in path order; the unchanged templates are not listed"
    );
    let patch = |path: &str| match &diff.files.iter().find(|f| f.path == path).unwrap().body {
        FileDiffBody::Patch(p) => p.clone(),
        other => panic!("{path} should be text: {other:?}"),
    };
    assert_eq!(
        patch(CSS),
        format!(
            "diff --git a/{CSS} b/{CSS}\n--- a/{CSS}\n+++ b/{CSS}\n@@ -1 +1 @@\n\
             -body {{ color: black; }}\n+body {{ color: red; }}\n"
        )
    );
    assert_eq!(
        patch(EXTRA),
        format!(
            "diff --git a/{EXTRA} b/{EXTRA}\nnew file mode 100644\n--- /dev/null\n\
             +++ b/{EXTRA}\n@@ -0,0 +1 @@\n+a {{}}\n"
        )
    );
    assert!(patch(COPY).contains("deleted file mode 100644\n--- a/"));
    assert!(patch(COPY).contains("\n-body { color: black; }\n"));

    // A binary file (the admin edits text only, so a deploy brings it): sizes and hashes.
    let logo = vec![0x89, b'P', b'N', b'G', 0x00];
    let mut files: BTreeMap<String, Vec<u8>> = a_files(THEME)
        .paths()
        .map(|p| (p.to_owned(), a_files(THEME).get(p).unwrap().to_vec()))
        .collect();
    files.insert(LOGO.to_owned(), logo.clone());
    let new_base = record_newest(h, THEME, &ThemeFiles::new(files).unwrap()).await;
    let mut tree = h.themes.revision(THEME, 2).await.unwrap().tree;
    tree.insert(LOGO.to_owned(), TreeEntry::of(&logo));
    let deploy = RevisionMeta::system(Source::Deploy, &new_base, "deploy");
    commit(h, THEME, tree, deploy).await;
    let binary = h
        .themes
        .diff(
            THEME,
            Side::Tree(At::Revision(2)),
            Side::Tree(At::Revision(3)),
        )
        .await
        .unwrap();
    assert_eq!(binary.files.len(), 1);
    assert_eq!(binary.files[0].status, FileStatus::Modified);
    assert_eq!(
        binary.files[0].body,
        FileDiffBody::Binary {
            old_size: Some(PNG.len() as u64),
            new_size: Some(5),
            old_sha256: Some(TreeEntry::of(PNG).sha256),
            new_sha256: Some(TreeEntry::of(&logo).sha256),
        }
    );

    // The reverse diff swaps added and deleted; a state against itself is empty.
    let back = h
        .themes
        .diff(
            THEME,
            Side::Tree(At::Revision(2)),
            Side::Tree(At::Revision(1)),
        )
        .await
        .unwrap();
    let status = |p: &str| back.files.iter().find(|f| f.path == p).unwrap().status;
    assert_eq!(status(EXTRA), FileStatus::Deleted);
    assert_eq!(status(COPY), FileStatus::Added);
    let same = h
        .themes
        .diff(THEME, Side::Tree(At::Live), Side::Tree(At::Revision(3)))
        .await
        .unwrap();
    assert!(same.files.is_empty());
    let missing = h
        .themes
        .diff(THEME, Side::Tree(At::Revision(9)), Side::Tree(At::Live))
        .await;
    assert!(matches!(missing, Err(StoredThemeError::NotFound(_))));
}

pub(super) async fn a_diff_reaches_the_draft_and_the_base(h: &Harness) {
    let bases = two_bases(h).await;
    // Live r4 against its base B: only the stylesheet was edited.
    let edited = h
        .themes
        .diff(THEME, Side::BaseOf(At::Live), Side::Tree(At::Live))
        .await
        .unwrap();
    let paths: Vec<&str> = edited.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [CSS]);
    let changes = h
        .themes
        .changes_against_base(THEME, At::Live)
        .await
        .unwrap();
    assert_eq!(
        (changes.modified.clone(), changes.added.len()),
        (vec![CSS.to_owned()], 0)
    );
    // r2 against its own base A, through its revision.
    let r2 = h
        .themes
        .changes_against_base(THEME, At::Revision(2))
        .await
        .unwrap();
    assert_eq!(r2.modified, [CSS]);
    // The draft, against live.
    h.themes
        .write_files(&h.admin, THEME, 0, &[write(EXTRA, "h {}\n")])
        .await
        .unwrap();
    let draft = h
        .themes
        .diff(THEME, Side::Tree(At::Live), Side::Tree(At::Draft))
        .await
        .unwrap();
    assert_eq!(draft.files.len(), 1);
    assert_eq!(draft.files[0].status, FileStatus::Added);
    // The two bases themselves.
    let a_to_b = h
        .themes
        .diff(THEME, Side::BaseOf(At::Revision(1)), Side::BaseOf(At::Live))
        .await
        .unwrap();
    let paths: Vec<&str> = a_to_b.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [B_ADDED, "base.html"]);
    assert_ne!(bases.a, bases.b);
}

pub(super) async fn a_file_reads_as_of_any_revision(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("v2 {}", &h.admin).await;
    h.publish_css("v3 {}", &h.admin).await;
    for (n, want) in [
        (1, &b"body { color: black; }\n"[..]),
        (2, b"v2 {}"),
        (3, b"v3 {}"),
    ] {
        let file = h
            .themes
            .read_file(THEME, At::Revision(n), CSS)
            .await
            .unwrap();
        assert_eq!(file.bytes, want, "r{n}");
    }
    let gone = h
        .themes
        .read_file(THEME, At::Revision(2), "nope.html")
        .await;
    assert!(matches!(gone, Err(StoredThemeError::NotFound(_))));
}

pub(super) async fn reset_puts_the_bases_files_into_the_draft(h: &Harness) {
    two_bases(h).await;
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            0,
            &[
                write("base.html", "mine\n"),
                write(EXTRA, "h {}\n"),
                delete(B_ADDED),
            ],
        )
        .await
        .unwrap();
    let paths = [CSS.to_owned(), EXTRA.to_owned(), B_ADDED.to_owned()];
    let reset = h
        .themes
        .reset_files(&h.admin, THEME, draft.version, Some(&paths))
        .await
        .unwrap();
    assert_eq!(reset.version, draft.version + 1);
    let base = h
        .themes
        .diff(THEME, Side::BaseOf(At::Draft), Side::Tree(At::Draft))
        .await
        .unwrap();
    let left: Vec<&str> = base.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(left, ["base.html"], "only the file not reset still differs");
    assert!(
        reset.tree.get(EXTRA).is_none(),
        "a file the base lacks is removed"
    );
    let rows = audit_rows(h, THEME).await;
    let row = rows
        .iter()
        .find(|r| r.action == Some(ThemeAction::Reset))
        .expect("a reset row");
    assert_eq!(row.paths, [B_ADDED, EXTRA, CSS]);
    assert_eq!(row.draft, reset.id.0);

    // All of them: the draft is the base again, and publishing it is the revision.
    let all = h
        .themes
        .reset_files(&h.admin, THEME, reset.version, None)
        .await
        .unwrap();
    assert_eq!(all.tree, super::super::Tree::of_files(&b_files(THEME)));
    let r5 = h
        .themes
        .publish(&h.admin, THEME, all.version, "back to the files", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!(r5.number, 5);
    assert!(
        h.themes
            .changes_against_base(THEME, At::Live)
            .await
            .unwrap()
            .is_empty()
    );
}

pub(super) async fn reset_refuses_what_it_cannot_do(h: &Harness) {
    two_bases(h).await;
    // With no draft, version 0 starts one from live and resets it.
    let started = h
        .themes
        .reset_files(&h.admin, THEME, 0, Some(&[CSS.to_owned()]))
        .await
        .unwrap();
    assert_eq!(
        started.tree.get(CSS),
        super::super::Tree::of_files(&b_files(THEME)).get(CSS)
    );
    let stale = h.themes.reset_files(&h.admin, THEME, 0, None).await;
    assert!(
        matches!(stale, Err(StoredThemeError::Conflict(_))),
        "{stale:?}"
    );
    let wrong = h
        .themes
        .reset_files(&h.admin, THEME, started.version + 1, None)
        .await;
    assert!(matches!(wrong, Err(StoredThemeError::Conflict(_))));
    for bad in [
        vec!["nowhere.html".to_owned()],
        vec![CSS.to_owned(), CSS.to_owned()],
    ] {
        let refused = h
            .themes
            .reset_files(&h.admin, THEME, started.version, Some(&bad))
            .await;
        assert!(
            matches!(refused, Err(StoredThemeError::InvalidInput { .. })),
            "{bad:?}: {refused:?}"
        );
    }
    // Resetting what already matches the base changes nothing, and is refused.
    let noop = h
        .themes
        .reset_files(&h.admin, THEME, started.version, Some(&[CSS.to_owned()]))
        .await;
    assert!(
        matches!(noop, Err(StoredThemeError::InvalidInput { .. })),
        "{noop:?}"
    );
    assert_eq!(
        h.themes.draft(THEME).await.unwrap().unwrap().version,
        started.version,
        "a refused reset changes nothing"
    );
}

pub(super) async fn a_store_owned_theme_has_no_base_to_reset_to(h: &Harness) {
    let mut lineage = lineage(THEME);
    lineage.origin = super::super::Origin::Store;
    lineage.meta = super::super::RevisionMeta::system(super::super::Source::Import, "", "import");
    h.themes
        .create_lineage(&lineage, &theme_files(THEME))
        .await
        .unwrap();
    let refused = h.themes.reset_files(&h.admin, THEME, 0, None).await;
    assert!(matches!(
        refused,
        Err(StoredThemeError::InvalidInput { .. })
    ));
    // Its diff against its (empty) base lists every file as added.
    let changes = h
        .themes
        .changes_against_base(THEME, At::Live)
        .await
        .unwrap();
    assert_eq!(changes.added.len(), theme_files(THEME).paths().count());
}
