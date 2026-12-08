//! Exporting a theme's changes (`docs/design/theme-editing-surface.md`, section 8.1): the
//! patch `git apply` takes onto the base folder, the folder export and its base check, a
//! store-owned theme's whole-tree export, and the draft and past revisions.

use std::path::Path;
use std::process::Command;

use super::super::{
    At, FileChange, FileStatus, FolderExportError, NewLineage, Origin, RevisionMeta, Source,
    ThemeExport, Tree, folder_hash,
};
use super::folders::{edit, hash, local, v1};
use super::*;
use crate::themes::files::ThemeFiles;

const SPACED: &str = "assets/css/my extra.css";
const NO_NEWLINE: &str = "assets/css/tail.css";
const COPY: &str = "assets/css/copy.css";

/// Write `files` into `dir`, as a checkout of the theme would hold them.
pub(crate) fn materialize(dir: &Path, files: &ThemeFiles) {
    for path in files.paths() {
        let target = dir.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, files.get(path).unwrap()).unwrap();
    }
}

impl Harness {
    /// Boot on [`v1`], then publish a modified template, a modified stylesheet holding lone
    /// carriage returns, an added file whose path holds a space, an added file with no final newline, and a deleted file. Returns
    /// the live tree hash.
    async fn edit_every_way(&self) -> String {
        self.boot(&v1(), None).await;
        self.draft_write("home.html", &edit("home.html", 1)).await;
        // Lone carriage returns stay inside their lines, as git reads them.
        self.draft_write(CSS, "body {\r color: navy; }\nhr {\r}\n")
            .await;
        self.draft_write(SPACED, "p { margin: 0; }\n").await;
        self.draft_write(NO_NEWLINE, "a { b: c; }").await;
        let draft = self.themes.draft(THEME).await.unwrap().unwrap();
        let delete = FileChange::Delete {
            path: COPY.to_owned(),
        };
        self.themes
            .write_files(&self.admin, THEME, draft.version, &[delete])
            .await
            .expect("delete a file");
        self.publish_draft().await.tree_hash
    }

    async fn export_live(&self) -> ThemeExport {
        self.themes
            .export(THEME, At::Live)
            .await
            .expect("export live")
    }
}

/// `git <args>` in `dir`, which must succeed.
fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(super) async fn a_patch_applies_onto_the_base_folder_and_hashes_to_live(h: &Harness) {
    let live = h.edit_every_way().await;
    let export = h.export_live().await;
    assert_eq!(export.base_hash, hash(&v1()));
    assert_eq!(export.tree_hash, live);
    assert_eq!(export.revision, Some(h.state(THEME).await.live));
    let statuses: Vec<(&str, FileStatus)> = export
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status))
        .collect();
    assert_eq!(
        statuses,
        [
            (COPY, FileStatus::Deleted),
            (SPACED, FileStatus::Added),
            (CSS, FileStatus::Modified),
            (NO_NEWLINE, FileStatus::Added),
            ("home.html", FileStatus::Modified),
        ]
    );
    assert!(export.files.iter().all(|f| !f.binary));
    assert!(
        export
            .patch
            .contains(&format!("theme: {THEME}\nfrom: live revision"))
            && export.patch.contains(&format!("base: {}\n", hash(&v1()))),
        "{}",
        export.patch
    );

    // From the repo root, as the design documents it.
    let repo = tempfile::tempdir().unwrap();
    let folder = repo.path().join("themes").join(THEME);
    materialize(&folder, &v1());
    git(repo.path(), &["init", "-q"]);
    let patch = repo.path().join("out.patch");
    std::fs::write(&patch, &export.patch).unwrap();
    git(
        repo.path(),
        &[
            "apply",
            &format!("--directory=themes/{THEME}"),
            patch.to_str().unwrap(),
        ],
    );
    assert_eq!(folder_hash(&folder).unwrap(), live, "the folder is live");
}

pub(super) async fn into_a_folder_at_the_base_writes_live_and_the_change_dissolves(h: &Harness) {
    let live = h.edit_every_way().await;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(THEME);
    materialize(&folder, &v1());
    // Files the loader never reads do not count towards the base, and stay.
    std::fs::write(folder.join("README.md"), "notes").unwrap();
    let export = h.export_live().await;
    let done = export.write_into(&folder).expect("write into the base");
    assert_eq!(done.removed, [COPY]);
    assert_eq!(done.written, [SPACED, CSS, NO_NEWLINE, "home.html"]);
    assert_eq!(folder_hash(&folder).unwrap(), live);
    assert!(!folder.join(COPY).exists());
    assert!(folder.join("README.md").exists());
    let leftovers: Vec<_> = std::fs::read_dir(folder.join("assets/css"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // Committed and deployed, the folder is the next base: the customization dissolves.
    let deployed = ThemeFiles::read_dir(&folder).unwrap();
    h.boot(&deployed, None).await;
    let status = h
        .themes
        .status(THEME, &local(&deployed))
        .await
        .unwrap()
        .unwrap();
    assert!(!status.customized);
    assert!(h.export_live().await.is_empty());
}

pub(super) async fn into_a_folder_off_the_base_writes_nothing(h: &Harness) {
    h.edit_every_way().await;
    let export = h.export_live().await;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(THEME);
    let mut moved = v1().into_map();
    moved.insert("home.html".to_owned(), b"{# a newer commit #}\n".to_vec());
    let moved = ThemeFiles::new(moved).unwrap();
    materialize(&folder, &moved);
    let err = export.write_into(&folder).unwrap_err();
    assert_eq!(
        err,
        FolderExportError::BaseMismatch {
            dir: folder.clone(),
            expected: hash(&v1()),
            found: hash(&moved),
        }
    );
    assert_eq!(
        ThemeFiles::read_dir(&folder).unwrap(),
        moved,
        "nothing was written"
    );
    // A missing folder is the empty tree, which is not this file theme's base either.
    let missing = dir.path().join("absent");
    assert!(matches!(
        export.write_into(&missing),
        Err(FolderExportError::BaseMismatch { .. })
    ));
    assert!(!missing.exists());
}

pub(super) async fn a_store_owned_theme_exports_whole_with_its_binaries(h: &Harness) {
    let mut meta = RevisionMeta::system(Source::Import, "", "Imported");
    meta.deploy = None;
    let lineage = NewLineage {
        theme_id: THEME.to_owned(),
        origin: Origin::Store,
        name: "Stored".to_owned(),
        meta,
        newest_built_at: None,
    };
    let (_, r1) = h.themes.create_lineage(&lineage, &v1()).await.unwrap();
    let export = h.export_live().await;
    assert_eq!(export.base_hash, Tree::new().hash(), "the empty tree");
    assert_eq!(export.files.len(), v1().paths().count());
    assert!(export.files.iter().all(|f| f.status == FileStatus::Added));
    let logo = export.files.iter().find(|f| f.path == LOGO).unwrap();
    assert!(logo.binary);
    assert_eq!(logo.content.as_deref(), Some(PNG));
    assert!(
        export.patch.contains(&format!(
            "diff --git a/{LOGO} b/{LOGO}\nnew file mode 100644\n"
        )) && export.patch.contains("GIT binary patch\nliteral 10\n"),
        "{}",
        export.patch
    );

    // The patch alone brings the whole theme, logo included, into an empty folder.
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    let patch = repo.path().join("out.patch");
    std::fs::write(&patch, &export.patch).unwrap();
    git(
        repo.path(),
        &[
            "apply",
            "--directory=themes/new-theme",
            patch.to_str().unwrap(),
        ],
    );
    let applied = repo.path().join("themes/new-theme");
    assert_eq!(folder_hash(&applied).unwrap(), r1.tree_hash);
    assert_eq!(std::fs::read(applied.join(LOGO)).unwrap(), PNG);

    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("new-theme");
    export
        .write_into(&folder)
        .expect("an absent folder is empty");
    assert_eq!(folder_hash(&folder).unwrap(), r1.tree_hash);
}

/// A replaced image, an added font and a deleted image, each as an upload would write them.
const NEW_LOGO: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\x01\xff\xfe\x00 new logo";
const FONT: &str = "assets/fonts/body.woff2";
const ICON: &str = "assets/img/old-icon.png";

pub(super) async fn a_binary_change_applies_onto_the_base_with_git(h: &Harness) {
    let mut base = v1().into_map();
    base.insert(ICON.to_owned(), PNG.to_vec());
    let base = ThemeFiles::new(base).unwrap();
    h.boot(&base, None).await;
    let font: Vec<u8> = b"wOF2\0\x01\0\0".iter().copied().chain(0..=255u8).collect();
    let changes = [
        FileChange::Write {
            path: LOGO.to_owned(),
            content: NEW_LOGO.to_vec(),
        },
        FileChange::Write {
            path: FONT.to_owned(),
            content: font.clone(),
        },
        FileChange::Delete {
            path: ICON.to_owned(),
        },
    ];
    h.themes
        .write_files(&h.admin, THEME, 0, &changes)
        .await
        .expect("images and fonts are written");
    let live = h.publish_draft().await.tree_hash;
    let export = h.export_live().await;
    let binaries: Vec<(&str, FileStatus, bool)> = export
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status, f.binary))
        .collect();
    assert_eq!(
        binaries,
        [
            (FONT, FileStatus::Added, true),
            (LOGO, FileStatus::Modified, true),
            (ICON, FileStatus::Deleted, true),
        ]
    );

    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(THEME);
    materialize(&folder, &base);
    git(&folder, &["init", "-q"]);
    let patch = dir.path().join("out.patch");
    std::fs::write(&patch, &export.patch).unwrap();
    git(&folder, &["apply", "--check", patch.to_str().unwrap()]);
    git(&folder, &["apply", patch.to_str().unwrap()]);
    assert_eq!(folder_hash(&folder).unwrap(), live, "the folder is live");
    assert_eq!(std::fs::read(folder.join(LOGO)).unwrap(), NEW_LOGO);
    assert_eq!(std::fs::read(folder.join(FONT)).unwrap(), font);
    assert!(!folder.join(ICON).exists());

    // In reverse it restores the base, byte for byte.
    git(&folder, &["apply", "-R", patch.to_str().unwrap()]);
    assert_eq!(folder_hash(&folder).unwrap(), hash(&base));

    // A logo that moved on since the base is refused, not overwritten.
    std::fs::write(folder.join(LOGO), b"\x89PNG\r\n\x1a\n someone else's").unwrap();
    let out = Command::new("git")
        .args(["apply", patch.to_str().unwrap()])
        .current_dir(&folder)
        .output()
        .unwrap();
    assert!(!out.status.success(), "a moved-on image is not patched");
    assert_eq!(
        std::fs::read(folder.join(LOGO)).unwrap(),
        b"\x89PNG\r\n\x1a\n someone else's"
    );
}

pub(super) async fn the_draft_and_a_revision_export_against_their_bases(h: &Harness) {
    h.boot(&v1(), None).await;
    let r2 = h.publish_edit("home.html", &edit("home.html", 1)).await;
    h.publish_edit("404.html", &edit("404.html", 1)).await;
    h.draft_write(CSS, "body { color: red; }\n").await;

    assert!(
        h.themes
            .export(THEME, At::Revision(1))
            .await
            .unwrap()
            .is_empty()
    );
    let at_r2 = h.themes.export(THEME, At::Revision(2)).await.unwrap();
    assert_eq!((at_r2.revision, at_r2.tree_hash), (Some(2), r2.tree_hash));
    let paths: Vec<&str> = at_r2.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["home.html"]);
    assert!(at_r2.patch.contains("from: revision 2\n"));

    let draft = h.themes.export(THEME, At::Draft).await.unwrap();
    assert_eq!(draft.revision, None);
    assert_eq!(draft.base_hash, hash(&v1()));
    let paths: Vec<&str> = draft.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["404.html", CSS, "home.html"]);
    assert!(draft.patch.contains("from: the draft\n"));

    let err = h.themes.export(THEME, At::Revision(9)).await.unwrap_err();
    assert_eq!(err.code(), "not_found");
    let err = h.themes.export("nope", At::Live).await.unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[cfg(unix)]
#[test]
fn a_write_through_a_symlink_in_the_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (folder, outside) = (dir.path().join("theme"), dir.path().join("outside"));
    materialize(&folder, &v1());
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("assets/js")).unwrap();
    let base = folder_hash(&folder).unwrap();
    let export = ThemeExport {
        theme_id: THEME.to_owned(),
        from: At::Live,
        revision: Some(2),
        tree_hash: String::new(),
        base_hash: base,
        files: vec![super::super::ExportedFile {
            path: "assets/js/x.js".to_owned(),
            status: FileStatus::Added,
            content: Some(b"1".to_vec()),
            binary: false,
        }],
        patch: String::new(),
    };
    let err = export.write_into(&folder).unwrap_err();
    assert!(matches!(err, FolderExportError::Unsafe { .. }), "{err}");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn a_path_outside_a_theme_tree_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("theme");
    materialize(&folder, &v1());
    let base = folder_hash(&folder).unwrap();
    let file = |path: &str| super::super::ExportedFile {
        path: path.to_owned(),
        status: FileStatus::Added,
        content: Some(b"x".to_vec()),
        binary: false,
    };
    let export = ThemeExport {
        theme_id: THEME.to_owned(),
        from: At::Live,
        revision: Some(2),
        tree_hash: String::new(),
        base_hash: base.clone(),
        files: vec![file("assets/a.css"), file("../escape.css")],
        patch: String::new(),
    };
    let err = export.write_into(&folder).unwrap_err();
    assert!(matches!(err, FolderExportError::Unsafe { .. }), "{err}");
    assert!(!dir.path().join("escape.css").exists());
    assert!(!folder.join("assets/a.css").exists());
    assert_eq!(folder_hash(&folder).unwrap(), base);
}

#[test]
fn a_folder_where_a_file_goes_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("theme");
    materialize(&folder, &v1());
    // A folder the loader reads nothing from (it holds only a hidden file).
    std::fs::create_dir_all(folder.join("assets/z.css")).unwrap();
    std::fs::write(folder.join("assets/z.css/.keep"), "").unwrap();
    let base = folder_hash(&folder).unwrap();
    let file = |path: &str| super::super::ExportedFile {
        path: path.to_owned(),
        status: FileStatus::Added,
        content: Some(b"x".to_vec()),
        binary: false,
    };
    let export = ThemeExport {
        theme_id: THEME.to_owned(),
        from: At::Live,
        revision: Some(2),
        tree_hash: String::new(),
        base_hash: base.clone(),
        files: vec![file("assets/a.css"), file("assets/z.css")],
        patch: String::new(),
    };
    let err = export.write_into(&folder).unwrap_err();
    assert!(matches!(err, FolderExportError::Unsafe { .. }), "{err}");
    assert!(!folder.join("assets/a.css").exists());
}

#[test]
fn an_empty_folder_where_a_file_goes_is_cleared() {
    for empty in ["assets/z.css", "assets/z.css/sub"] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("theme");
        materialize(&folder, &v1());
        std::fs::create_dir_all(folder.join(empty)).unwrap();
        let mut live = v1().into_map();
        live.insert("assets/a.css".to_owned(), b"a".to_vec());
        live.insert("assets/z.css".to_owned(), b"z".to_vec());
        let live = ThemeFiles::new(live).unwrap();
        let file = |path: &str, body: &[u8]| super::super::ExportedFile {
            path: path.to_owned(),
            status: FileStatus::Added,
            content: Some(body.to_vec()),
            binary: false,
        };
        let export = ThemeExport {
            theme_id: THEME.to_owned(),
            from: At::Live,
            revision: Some(2),
            tree_hash: hash(&live),
            base_hash: hash(&v1()),
            files: vec![file("assets/a.css", b"a"), file("assets/z.css", b"z")],
            patch: String::new(),
        };
        export
            .write_into(&folder)
            .unwrap_or_else(|e| panic!("{empty}: {e}"));
        assert_eq!(folder_hash(&folder).unwrap(), hash(&live), "{empty}");
    }
}

#[test]
fn a_folder_the_export_empties_can_become_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("theme");
    let mut base = v1().into_map();
    base.insert("assets/x/y.css".to_owned(), b"y".to_vec());
    let base = ThemeFiles::new(base).unwrap();
    materialize(&folder, &base);
    let mut live = v1().into_map();
    live.insert("assets/x".to_owned(), b"now a file".to_vec());
    let live = ThemeFiles::new(live).unwrap();
    let export = ThemeExport {
        theme_id: THEME.to_owned(),
        from: At::Live,
        revision: Some(2),
        tree_hash: hash(&live),
        base_hash: hash(&base),
        files: vec![
            super::super::ExportedFile {
                path: "assets/x".to_owned(),
                status: FileStatus::Added,
                content: Some(b"now a file".to_vec()),
                binary: false,
            },
            super::super::ExportedFile {
                path: "assets/x/y.css".to_owned(),
                status: FileStatus::Deleted,
                content: None,
                binary: false,
            },
        ],
        patch: String::new(),
    };
    export
        .write_into(&folder)
        .expect("the folder is emptied first");
    assert_eq!(folder_hash(&folder).unwrap(), hash(&live));
}

#[test]
fn a_missing_folder_has_no_base_hash() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent");
    assert_eq!(
        folder_hash(&missing),
        Err(FolderExportError::NotAFolder(missing))
    );
}
