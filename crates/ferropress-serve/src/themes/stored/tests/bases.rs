//! Histories over two recorded file bases, for the revert, reset and diff tests: a theme
//! that boots on base A, is edited, then gets a deploy of base B.

use std::collections::BTreeMap;

use ferropress_core::theme_audit::{self, ThemeChangeRow};

use super::super::boot::{BootAction, FolderTheme, bytes_by_sha};
use super::super::merge::three_way;
use super::super::{RevisionMeta, Source, StateChange, ThemeBase, ThemeState, Tree};
use super::*;
use crate::themes::files::ThemeFiles;

/// Base B's `base.html`: A's with an edit of its own.
pub(crate) fn b_base_html(theme: &str) -> Vec<u8> {
    edited(theme, "base.html", 100).into_bytes()
}
/// A file base B adds.
pub(crate) const B_ADDED: &str = "assets/css/b.css";

/// The two bases' tree hashes.
pub(crate) struct Bases {
    pub a: String,
    pub b: String,
}

/// Base A: the harness's theme files.
pub(crate) fn a_files(theme: &str) -> ThemeFiles {
    theme_files(theme)
}

/// Base B: A with a new `base.html` and one more stylesheet.
pub(crate) fn b_files(theme: &str) -> ThemeFiles {
    let mut files: BTreeMap<String, Vec<u8>> = a_files(theme)
        .paths()
        .map(|p| (p.to_owned(), a_files(theme).get(p).unwrap().to_vec()))
        .collect();
    files.insert("base.html".to_owned(), b_base_html(theme));
    files.insert(B_ADDED.to_owned(), b"added by B".to_vec());
    ThemeFiles::new(files).expect("a valid tree")
}

/// Start `theme`'s lineage on its folder `files` as a first boot does: revision 1 and the
/// recorded base, which is the newest. Returns the base's hash.
pub(crate) async fn boot_first(h: &Harness, theme: &str, files: &ThemeFiles) -> String {
    let tree = Tree::of_files(files);
    let hash = tree.hash();
    let mut lineage = lineage(theme);
    lineage.meta = RevisionMeta::system(Source::Deploy, &hash, "First boot");
    let base = ThemeBase {
        id: ferropress_core::value::ObjectId(0),
        tree_hash: hash.clone(),
        theme_id: theme.to_owned(),
        tree,
        first_seen: 1,
        newest_since: Some(1),
        built_at: None,
    };
    h.themes
        .create_lineage_with(&lineage, files, Some(&base))
        .await
        .expect("first boot");
    hash
}

/// Record `files` as `theme`'s newest base, as a new image's first boot does, without
/// rebasing. Returns the base's hash.
pub(crate) async fn record_newest(h: &Harness, theme: &str, files: &ThemeFiles) -> String {
    let state = h.state(theme).await;
    let tree = Tree::of_files(files);
    h.themes
        .record_base(&state, &tree, None, true, &bytes_by_sha(files))
        .await
        .expect("record the base");
    tree.hash()
}

/// Commit `tree` as `theme`'s next revision, with `meta`'s source and base, past the gate
/// (as a deploy commits). Its blobs must be stored already.
pub(crate) async fn commit(h: &Harness, theme: &str, tree: Tree, meta: RevisionMeta) {
    commit_bytes(h, theme, tree, meta, &BTreeMap::new()).await;
}

/// [`commit`], storing `bytes` (by SHA-256) for blobs the tree brings.
pub(crate) async fn commit_bytes(
    h: &Harness,
    theme: &str,
    tree: Tree,
    meta: RevisionMeta,
    bytes: &BTreeMap<String, Vec<u8>>,
) {
    let state: ThemeState = h.state(theme).await;
    h.themes
        .commit_revision(&state, tree, meta, StateChange::default(), None, bytes)
        .await
        .expect("commit the revision");
}

/// Publish one file's new text, as the admin.
pub(crate) async fn publish_file(h: &Harness, theme: &str, path: &str, text: &str) {
    let draft = h
        .themes
        .write_files(&h.admin, theme, 0, &[write(path, text)])
        .await
        .unwrap();
    h.themes
        .publish(
            &h.admin,
            theme,
            draft.version,
            &format!("edit {path}"),
            &h.site,
        )
        .await
        .unwrap();
}

/// [`THEME`]'s history over bases A and B: r1 deploy (A), r2 the admin's stylesheet edit
/// (A), r3 the deploy of B merged with that edit, r4 another stylesheet edit (B).
pub(crate) async fn two_bases(h: &Harness) -> Bases {
    let a = boot_first(h, THEME, &a_files(THEME)).await;
    publish_file(h, THEME, CSS, "r2's edit {}").await;
    let b = record_newest(h, THEME, &b_files(THEME)).await;
    let live = h.themes.revision(THEME, 2).await.unwrap().tree;
    let merge = three_way(
        &Tree::of_files(&a_files(THEME)),
        &live,
        &Tree::of_files(&b_files(THEME)),
    );
    assert!(merge.is_clean());
    let mut deploy = RevisionMeta::system(Source::Deploy, &b, "deploy");
    deploy.deploy = Some(serde_json::json!({ "base_hash": b, "merged": true }));
    commit(h, THEME, merge.tree, deploy).await;
    publish_file(h, THEME, CSS, "r4 {}").await;
    Bases { a, b }
}

/// A second theme whose r2 edits `base.html`, which base B also changes: r1 deploy (A),
/// r2 the admin's `base.html` edit (A), r3 the admin's publish that resolved the deploy's
/// conflict by taking B's files (B), r4 a stylesheet edit (B). Returns it and B's hash.
pub(crate) async fn conflicting_bases(h: &Harness) -> (&'static str, String) {
    const OTHER: &str = "other";
    boot_first(h, OTHER, &a_files(OTHER)).await;
    publish_file(h, OTHER, "base.html", &edited(OTHER, "base.html", 2)).await;
    let b = record_newest(h, OTHER, &b_files(OTHER)).await;
    let resolved = RevisionMeta::by(&h.admin, Source::Admin, &b, "take the new files");
    commit(h, OTHER, Tree::of_files(&b_files(OTHER)), resolved).await;
    publish_file(h, OTHER, CSS, "r4 {}").await;
    (OTHER, b)
}

/// Boot an instance whose [`THEME`] folder holds `files`, and say what its base check did.
pub(crate) async fn boot_folder(h: &Harness, files: ThemeFiles) -> BootAction {
    let folder = FolderTheme {
        theme_id: THEME.to_owned(),
        name: "Bold".to_owned(),
        dir: std::path::PathBuf::from("/themes/bold"),
        files,
    };
    h.themes
        .check_base(&folder, None, &h.site)
        .await
        .expect("the base check")
        .action
}

/// The theme's audit trail.
pub(crate) async fn audit_rows(h: &Harness, theme: &str) -> Vec<ThemeChangeRow> {
    theme_audit::list(h.store.as_ref(), theme).await.unwrap()
}
