//! The `theme` subcommands, driven through the real `ferropress-server` binary on a fresh
//! store: `serve` records the example theme's first revision, a live edit and a draft are
//! stored through the stored-theme service (the admin and MCP routes that make them are
//! their own units), and then `theme status`, `theme history`, `theme base-hash` and `theme
//! export` read them back. The patch goes through `git apply` onto the base folder, the
//! folder export is refused off the base, and a deploy that conflicts with the live edit
//! shows in `theme status`.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;

use common::{BIN, Server, create_user, install_example_theme};
use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::actor::{Actor, Credential};
use ferropress_core::role::Role;
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::users;
use ferropress_serve::themes::stored::{
    FileChange, RevisionMeta, Source, StateChange, StoredThemes, TreeEntry, folder_hash, sha256_hex,
};
use ferropress_store_embedded::EmbeddedStore;

const THEME: &str = "minimal";
const EXTRA_CSS: &str = "assets/css/extra.css";
const MARK: &str = "assets/img/mark.svg";

/// `ferropress-server theme <args>` in `work`, on the store and blobs `serve` uses there.
fn theme(work: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(BIN);
    command.current_dir(work).arg("theme").args(args);
    if !matches!(args.first(), Some(&"base-hash" | &"--help")) {
        command
            .arg("--data-dir")
            .arg(work.join("db"))
            .arg("--blob-dir")
            .arg(work.join("blobs"));
    }
    command
        .env_remove("FERROPRESS_STORE")
        .env_remove("FERROPRESS_THEMES_DIR")
        .output()
        .expect("run ferropress-server theme")
}

/// The standard output of a `theme` command that must succeed.
fn ok(work: &Path, args: &[&str]) -> String {
    let out = theme(work, args);
    assert!(
        out.status.success(),
        "theme {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 output")
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// `path` of the example theme with a template comment appended.
fn appended(folder: &Path, path: &str, comment: &str) -> String {
    let text = std::fs::read_to_string(folder.join(path)).unwrap();
    format!("{text}{{# {comment} #}}\n")
}

/// As Ada (an Administrator, in the admin), publish revision 2 of the example theme (a
/// modified template, an added stylesheet, a deleted image) and open a draft on it. Returns
/// revision 2's tree hash.
async fn edit_live(work: &Path, folder: &Path) -> String {
    let store = Arc::new(EmbeddedStore::open(work.join("db")).expect("open the store"));
    let themes = StoredThemes::new(
        store.clone(),
        Arc::new(LocalFsBlobStore::new(work.join("blobs"))),
    );
    let user = users::find_user_by(store.as_ref(), "slug", "ada")
        .await
        .unwrap()
        .expect("Ada exists")
        .id;
    let actor = Actor {
        user,
        name: "Ada".to_owned(),
        credential: Credential::Session,
    };
    let editor = ThemeEditor::authorize(actor, Role::Administrator).unwrap();
    let state = themes
        .state(THEME)
        .await
        .unwrap()
        .expect("serve recorded r1");
    let r1 = themes.revision(THEME, state.live).await.unwrap();
    let mut tree = r1.tree.clone();
    let mut bytes = BTreeMap::new();
    for (path, body) in [
        ("home.html", appended(folder, "home.html", "edited live")),
        (EXTRA_CSS, "p { margin: 0; }\n".to_owned()),
    ] {
        let body = body.into_bytes();
        tree.insert(path.to_owned(), TreeEntry::of(&body));
        bytes.insert(sha256_hex(&body), body);
    }
    tree.remove(MARK).expect("the example theme has the mark");
    let meta = RevisionMeta::by(&editor, Source::Admin, &r1.base_hash, "Mark the home page");
    let r2 = themes
        .commit_revision(&state, tree, meta, StateChange::default(), None, &bytes)
        .await
        .expect("publish revision 2");
    let draft = FileChange::Write {
        path: "404.html".to_owned(),
        content: appended(folder, "404.html", "draft").into_bytes(),
    };
    themes
        .write_files(&editor, THEME, 0, &[draft])
        .await
        .expect("open a draft");
    r2.tree_hash
}

#[test]
fn theme_status_history_and_export_read_the_store() {
    let work = tempfile::tempdir().expect("tempdir");
    let work = work.path();
    let folder = install_example_theme(work);
    create_user(work, "ada", "theme-cli-e2e-password");
    drop(Server::start(work));
    let base = folder_hash(&folder).unwrap();
    let live = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(edit_live(work, &folder));

    let help = ok(work, &["--help"]);
    for command in ["status", "history", "export", "base-hash"] {
        assert!(help.contains(&format!("  {command} ")), "{help}");
    }

    assert_eq!(
        ok(work, &["base-hash", "themes/minimal"]),
        format!("{base}\n")
    );

    let status = ok(work, &["status"]);
    for line in [
        "minimal (Minimal (example theme))\n",
        "  kind: files\n",
        "  live: revision 2\n",
        "  customized: yes\n",
        &format!("  base: current (newest files {base})\n"),
        "  themes dir: the newest files\n",
        "  conflicts: none\n",
        "  draft: version 1, from revision 2\n",
    ] {
        assert!(status.contains(line), "{line:?} in:\n{status}");
    }
    assert_eq!(ok(work, &["status", "--theme", THEME]), status);
    assert!(!theme(work, &["status", "--theme", "nope"]).status.success());
    copy_dir(&folder, &work.join("themes/fresh"));
    let toml = std::fs::read_to_string(work.join("themes/fresh/theme.toml")).unwrap();
    std::fs::write(
        work.join("themes/fresh/theme.toml"),
        toml.replacen("id = \"minimal\"", "id = \"fresh\"", 1),
    )
    .unwrap();
    let fresh = ok(work, &["status", "--theme", "fresh"]);
    assert!(fresh.contains("  status: not recorded yet"), "{fresh}");
    assert!(ok(work, &["status"]).contains(&fresh));
    std::fs::remove_dir_all(work.join("themes/fresh")).unwrap();

    let history = ok(work, &["history", "--theme", THEME]);
    let r2 = history.find("\nr2 ").expect("r2 listed");
    let r1 = history.find("\nr1 ").expect("r1 listed");
    assert!(r2 < r1, "newest first:\n{history}");
    for line in [
        "minimal (Minimal (example theme)): live revision 2 of 2\n",
        " admin by Ada  [live]\n",
        "  message: Mark the home page\n",
        &format!("  tree: {live}\n  base: {base}\n"),
        "  added: assets/css/extra.css\n  modified: home.html\n  deleted: assets/img/mark.svg\n",
        " deploy by the system\n",
        "  deploy: the files as deployed\n",
    ] {
        assert!(history.contains(line), "{line:?} in:\n{history}");
    }
    let one = ok(work, &["history", "--theme", THEME, "--limit", "1"]);
    assert!(one.contains("\nr2 ") && !one.contains("\nr1 "), "{one}");

    // The patch, applied from a repo root onto a copy of the base folder, gives live.
    let repo = work.join("repo");
    copy_dir(&folder, &repo.join("themes/minimal"));
    git(&repo, &["init", "-q"]);
    let out = theme(work, &["export", "--theme", THEME, "--patch", "out.patch"]);
    assert!(out.status.success());
    let summary = String::from_utf8_lossy(&out.stderr);
    assert!(summary.contains("the changes of 3 file(s)"), "{summary}");
    let patch = work.join("out.patch");
    git(
        &repo,
        &[
            "apply",
            "--directory=themes/minimal",
            patch.to_str().unwrap(),
        ],
    );
    assert_eq!(folder_hash(&repo.join("themes/minimal")).unwrap(), live);
    let stdout = ok(work, &["export", "--theme", THEME, "--patch", "-"]);
    assert_eq!(stdout, std::fs::read_to_string(&patch).unwrap());
    assert!(stdout.starts_with("Ferropress theme export\ntheme: minimal\n"));

    // Into a folder at the base: it becomes live. Off the base: refused, nothing written.
    let at_base = work.join("at-base");
    copy_dir(&folder, &at_base);
    let wrote = ok(work, &["export", "--theme", THEME, "--into", "at-base"]);
    assert!(wrote.contains("wrote 2 file(s) and removed 1"), "{wrote}");
    assert_eq!(folder_hash(&at_base).unwrap(), live);
    let moved = work.join("moved");
    copy_dir(&folder, &moved);
    std::fs::write(
        moved.join("base.html"),
        appended(&folder, "base.html", "newer"),
    )
    .unwrap();
    let before = folder_hash(&moved).unwrap();
    let out = theme(work, &["export", "--theme", THEME, "--into", "moved"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("is not the export's base"), "{err}");
    assert_eq!(folder_hash(&moved).unwrap(), before);
    assert!(!theme(work, &["export", "--theme", THEME]).status.success());

    // A deploy that changes the live-edited template conflicts, and status says so.
    std::fs::write(
        folder.join("home.html"),
        appended(&folder, "home.html", "upstream"),
    )
    .unwrap();
    let newest = folder_hash(&folder).unwrap();
    drop(Server::start(work));
    let status = ok(work, &["status"]);
    for line in [
        "  live: revision 2\n",
        &format!("  base: rebase pending from {base} onto the newest files {newest}\n"),
        "  themes dir: the newest files\n",
        "  conflicts: home.html\n",
    ] {
        assert!(status.contains(line), "{line:?} in:\n{status}");
    }
    let out = theme(
        work,
        &["export", "--theme", THEME, "--into", "themes/minimal"],
    );
    assert!(!out.status.success(), "the newest files are not the base");
}
