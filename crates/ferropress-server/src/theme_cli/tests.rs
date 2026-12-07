//! The `theme` subcommands' text for the cases the end-to-end test (`tests/theme_cli_e2e.rs`)
//! does not reach: a store-owned theme, a lineage behind its newest files, an older folder,
//! draft conflicts, folders not recorded yet, unreadable rows, a token's and a revert's
//! revisions, and binary files in an export.

use std::path::{Path, PathBuf};

use ferropress_core::value::ObjectId;
use ferropress_serve::themes::files::ThemeFiles;
use ferropress_serve::themes::stored::{
    At, Changes, Draft, ExportedFile, FileStatus, FolderScan, FolderTheme, LineageStatus,
    LocalFiles, LocalThemes, Origin, RevertMode, Revision, Source, ThemeExport, ThemeState,
    ThemeStatus, Tree, WrittenInto,
};
use serde_json::json;

use super::text;

fn state(theme_id: &str, origin: Origin) -> ThemeState {
    ThemeState {
        id: ObjectId(1),
        theme_id: theme_id.to_owned(),
        origin,
        name: format!("The {theme_id} theme"),
        head: 5,
        live: 4,
        newest_base: if origin == Origin::Files {
            "n".repeat(64)
        } else {
            String::new()
        },
        newest_built_at: None,
        pending_rebase: None,
        runtime_failures: None,
        failures_rev: 0,
        deleted_at: None,
        rev: 9,
    }
}

fn revision(number: u64, source: Source) -> Revision {
    Revision {
        id: ObjectId(10 + number),
        theme_id: "bold".to_owned(),
        number,
        parent: number - 1,
        source,
        tree: Tree::new(),
        tree_hash: "t".repeat(64),
        base_hash: "b".repeat(64),
        changes: Changes::default(),
        message: String::new(),
        created_at: 1_765_115_109_000,
        author_name: String::new(),
        via_token: String::new(),
        reverted_to: 0,
        revert_mode: None,
        deploy: None,
        forked_from_theme: String::new(),
        forked_from: None,
        resolutions: Vec::new(),
    }
}

fn status_text(report: &text::StatusReport<'_>) -> String {
    text::status(report).expect("the status renders")
}

#[test]
fn a_store_owned_theme_has_no_base_and_names_a_shadowing_folder() {
    let state = state("forked", Origin::Store);
    let out = status_text(&text::StatusReport {
        state: &state,
        status: Some(ThemeStatus {
            origin: Origin::Store,
            customized: false,
            lineage: None,
            local: Some(LocalFiles::ShadowedByStore {
                dir: PathBuf::from("themes/forked"),
            }),
        }),
        pending: None,
        draft: None,
    });
    assert_eq!(
        out,
        "forked (The forked theme)\n  kind: store-owned\n  live: revision 4\n  customized: no\n  \
         base: none (a store-owned theme has no files to rebase onto)\n  themes dir: \
         themes/forked has this store-owned theme's id, so it is skipped\n  conflicts: none\n  \
         draft: none\n\n"
    );
}

#[test]
fn a_lineage_behind_its_files_with_an_older_folder_and_a_conflicted_draft() {
    let mut state = state("bold", Origin::Files);
    state.deleted_at = Some(1_765_115_109_000);
    let draft = Draft {
        id: ObjectId(3),
        theme_id: "bold".to_owned(),
        version: 7,
        from_revision: 4,
        from_base: "b".repeat(64),
        chosen_base: String::new(),
        newest_at_choice: String::new(),
        revert: None,
        tree: Tree::new(),
        conflicts: Some(json!([
            { "path": "base.html", "base": null, "ours": null, "theirs": null },
            { "path": "home.html", "base": null, "ours": null, "theirs": null },
        ])),
        resolutions: Vec::new(),
    };
    let out = status_text(&text::StatusReport {
        state: &state,
        status: Some(ThemeStatus {
            origin: Origin::Files,
            customized: true,
            lineage: Some(LineageStatus::Behind),
            local: Some(LocalFiles::Older {
                base_hash: "o".repeat(64),
            }),
        }),
        pending: None,
        draft: Some(draft),
    });
    for line in [
        "  deleted: 2025-12-07T13:45:09Z\n",
        "  customized: yes\n",
        &format!(
            "  base: behind: the newest files {} are not rebased onto yet\n",
            "n".repeat(64)
        ),
        &format!("  themes dir: older files {}\n", "o".repeat(64)),
        "  draft: version 7, from revision 4, unresolved conflicts: base.html, home.html\n",
    ] {
        assert!(out.contains(line), "{line:?} in:\n{out}");
    }
}

#[test]
fn a_status_that_vanished_mid_read_says_so() {
    let state = state("bold", Origin::Files);
    let out = status_text(&text::StatusReport {
        state: &state,
        status: None,
        pending: None,
        draft: None,
    });
    assert!(out.ends_with("  status: unknown (the theme changed while it was read)\n\n"));
}

#[test]
fn folders_not_recorded_yet_and_unreadable_rows_are_listed() {
    let files = ThemeFiles::new(Default::default()).unwrap();
    let folder = |id: &str| FolderTheme {
        theme_id: id.to_owned(),
        name: id.to_owned(),
        dir: PathBuf::from(format!("themes/{id}")),
        files: files.clone(),
    };
    let local = LocalThemes::from_scan(&FolderScan {
        loaded: vec![folder("bold"), folder("fresh")],
        failed: Vec::new(),
    });
    assert_eq!(
        text::unrecorded(&local, &["bold"]),
        "fresh\n  kind: files\n  status: not recorded yet (the server records it when it boots \
         with this folder)\n\n"
    );
    assert_eq!(
        text::unreadable(""),
        "(unknown id)\n  status: unreadable (written by a newer Ferropress?)\n\n"
    );
}

#[test]
fn history_names_tokens_reverts_merged_deploys_and_store_bases() {
    let state = state("bold", Origin::Files);
    let mut by_token = revision(5, Source::Mcp);
    by_token.author_name = "Ada".to_owned();
    by_token.via_token = "7:fpat_a1b2".to_owned();
    by_token.message = "Undo the header\nIt broke the menu\n".to_owned();
    by_token.reverted_to = 2;
    by_token.revert_mode = Some(RevertMode::EditsOnly);
    by_token.changes.modified = vec!["base.html".to_owned(), "home.html".to_owned()];
    let mut merged = revision(4, Source::Deploy);
    merged.deploy = Some(json!({ "base_hash": "b", "merged": true }));
    merged.base_hash = String::new();
    let out = text::history(&state, &[by_token, merged]);
    assert_eq!(
        out,
        format!(
            "bold (The bold theme): live revision 4 of 5\n\
             \nr5 2025-12-07T13:45:09Z mcp by Ada (API token fpat_a1b2)\n  \
             message: Undo the header\n    It broke the menu\n  \
             reverted to: r2 edits_only\n  tree: {t}\n  base: {b}\n  \
             modified: base.html, home.html\n\
             \nr4 2025-12-07T13:45:09Z deploy by the system  [live]\n  \
             deploy: merged with live edits\n  tree: {t}\n  base: none\n",
            t = "t".repeat(64),
            b = "b".repeat(64),
        )
    );
}

#[test]
fn export_summaries_list_binary_files_and_what_was_written() {
    let export = ThemeExport {
        theme_id: "bold".to_owned(),
        from: At::Live,
        revision: Some(4),
        tree_hash: "t".repeat(64),
        base_hash: "b".repeat(64),
        files: vec![
            ExportedFile {
                path: "assets/img/logo.png".to_owned(),
                status: FileStatus::Modified,
                content: Some(vec![0xff]),
                in_patch: false,
            },
            ExportedFile {
                path: "home.html".to_owned(),
                status: FileStatus::Deleted,
                content: None,
                in_patch: true,
            },
        ],
        patch: String::new(),
    };
    assert_eq!(
        text::patch_summary(&export, Path::new("out.patch")),
        format!(
            "bold: wrote the changes of 2 file(s) against base {} to out.patch\n  \
             assets/img/logo.png is binary and not in the patch (modified): export it with \
             --into\n",
            "b".repeat(64)
        )
    );
    let done = WrittenInto {
        written: vec!["assets/img/logo.png".to_owned()],
        removed: vec!["home.html".to_owned()],
    };
    assert_eq!(
        text::into_summary(&export, Path::new("themes/bold"), &done),
        format!(
            "bold: wrote 1 file(s) and removed 1 in themes/bold; it now holds the live tree {}\n  \
             wrote assets/img/logo.png\n  removed home.html\n",
            "t".repeat(64)
        )
    );
}
