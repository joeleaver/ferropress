//! Store-free tests: tree hashing and change lists, the stored JSON shapes, reference-count
//! deltas, and the per-theme size caps.

use serde_json::json;

use super::super::blobs::ref_deltas;
use super::super::limits::{check_tree, check_written_file};
use super::super::records::{Revision, Source};
use super::super::{StoredThemeError, Tree, TreeEntry, sha256_hex};
use crate::themes::assets::{MAX_ASSET_BYTES, MAX_ASSET_FILES};

fn entry(bytes: &[u8]) -> TreeEntry {
    TreeEntry::of(bytes)
}

fn tree(files: &[(&str, &[u8])]) -> Tree {
    let mut t = Tree::new();
    for (path, bytes) in files {
        t.insert((*path).to_owned(), entry(bytes));
    }
    t
}

#[test]
fn the_tree_hash_covers_paths_and_bytes_but_not_insertion_order() {
    let a = tree(&[("base.html", b"x"), ("theme.toml", b"y")]);
    let b = tree(&[("theme.toml", b"y"), ("base.html", b"x")]);
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a.hash().len(), 64);
    assert_ne!(
        a.hash(),
        tree(&[("base.html", b"x"), ("theme.toml", b"z")]).hash()
    );
    assert_ne!(
        a.hash(),
        tree(&[("home.html", b"x"), ("theme.toml", b"y")]).hash()
    );
    // The length prefix keeps a path boundary from shifting unnoticed.
    assert_ne!(tree(&[("ab", b"1")]).hash(), tree(&[("a", b"1")]).hash());
    assert_ne!(Tree::new().hash(), a.hash());
}

#[test]
fn changes_list_added_modified_and_deleted_paths() {
    let parent = tree(&[("a", b"1"), ("b", b"2"), ("c", b"3")]);
    let child = tree(&[("a", b"1"), ("b", b"changed"), ("d", b"4")]);
    let changes = child.changes_from(&parent);
    assert_eq!(changes.added, ["d"]);
    assert_eq!(changes.modified, ["b"]);
    assert_eq!(changes.deleted, ["c"]);
    assert!(parent.changes_from(&parent).is_empty());
}

#[test]
fn trees_round_trip_through_json_and_malformed_ones_are_refused() {
    let t = tree(&[("assets/a.css", b"a"), ("base.html", b"b")]);
    let j = t.to_json();
    assert_eq!(j["base.html"]["size"], 1);
    assert_eq!(j["base.html"]["sha256"], sha256_hex(b"b"));
    assert_eq!(Tree::from_json(&j).unwrap(), t);
    for bad in [
        json!([]),
        json!({ "a": { "size": 1 } }),
        json!({ "a": { "sha256": "XYZ", "size": 1 } }),
        json!({ "a": { "sha256": sha256_hex(b"a").to_uppercase(), "size": 1 } }),
        json!({ "a": { "sha256": sha256_hex(b"a") } }),
    ] {
        assert!(
            matches!(Tree::from_json(&bad), Err(StoredThemeError::Store(_))),
            "{bad}"
        );
    }
}

#[test]
fn a_row_counts_a_blob_once_and_shared_blobs_do_not_move() {
    let old = tree(&[("a", b"same"), ("b", b"same"), ("c", b"gone")]);
    let new = tree(&[("a", b"same"), ("d", b"new"), ("e", b"new")]);
    let d = ref_deltas(Some(&old), Some(&new));
    assert_eq!(d.get(&sha256_hex(b"same")), None);
    assert_eq!(d.get(&sha256_hex(b"gone")), Some(&-1));
    assert_eq!(d.get(&sha256_hex(b"new")), Some(&1));
    assert_eq!(ref_deltas(None, Some(&old)).values().sum::<i64>(), 2);
    assert_eq!(ref_deltas(Some(&old), None).values().sum::<i64>(), -2);
}

#[test]
fn the_per_theme_asset_caps_hold() {
    let mut many = Tree::new();
    for i in 0..MAX_ASSET_FILES {
        many.insert(
            format!("assets/{i}.css"),
            TreeEntry {
                sha256: sha256_hex(b"x"),
                size: 1,
            },
        );
    }
    many.insert("base.html".into(), entry(b"templates do not count"));
    assert!(check_tree(&many).is_ok());
    many.insert("assets/one-more.css".into(), entry(b"x"));
    assert!(
        matches!(check_tree(&many), Err(StoredThemeError::InvalidInput { problems, .. }) if problems.len() == 1)
    );

    let mut heavy = Tree::new();
    for i in 0..4 {
        heavy.insert(
            format!("assets/{i}.css"),
            TreeEntry {
                sha256: sha256_hex(b"x"),
                size: MAX_ASSET_BYTES,
            },
        );
    }
    assert!(check_tree(&heavy).is_ok(), "exactly 64 MiB fits");
    heavy.insert(
        "assets/4.css".into(),
        TreeEntry {
            sha256: sha256_hex(b"x"),
            size: 1,
        },
    );
    assert!(check_tree(&heavy).is_err());
}

#[test]
fn a_tree_holds_at_most_the_page_templates_a_theme_may_declare() {
    use crate::page_templates::MAX_PAGE_TEMPLATES;
    let mut tree = Tree::new();
    for i in 0..MAX_PAGE_TEMPLATES {
        tree.insert(format!("page-t{i}.html"), entry(b"x"));
    }
    tree.insert(
        "page-wide.html".into(),
        entry(b"the built-in does not count"),
    );
    assert!(check_tree(&tree).is_ok());
    tree.insert("page-one-more.html".into(), entry(b"x"));
    let Err(StoredThemeError::InvalidInput { problems, .. }) = check_tree(&tree) else {
        panic!("a tree with one page template too many is refused");
    };
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].check, "page-template-count");
}

#[test]
fn written_files_are_checked_by_kind() {
    let ok = |path: &str, bytes: &[u8]| check_written_file(path, bytes).is_empty();
    let checks = |path: &str, bytes: &[u8]| -> Vec<String> {
        check_written_file(path, bytes)
            .into_iter()
            .map(|i| i.check)
            .collect()
    };
    assert!(ok("theme.toml", b"id = \"x\""));
    assert!(
        ok("assets/js/app.MJS", b"export {}"),
        "extensions ignore case"
    );
    assert!(ok("assets/icons/logo.svg", b"<svg/>"));
    assert!(
        ok("assets/fonts/a.woff2", b"wOF2\0\x01\0\0"),
        "a font is written"
    );
    assert!(
        ok("assets/img/A.PNG", b"\x89PNG\r\n\x1a\n\0"),
        "an image is written"
    );
    assert_eq!(
        checks("assets/fonts/a.woff2", b"x"),
        ["asset-content"],
        "a font that is not one"
    );
    assert_eq!(checks("assets/x.xml", b"<x/>"), ["asset-type"]);
    assert_eq!(
        checks("assets/css/a.css", &[0xc3]),
        ["text-encoding"],
        "a text asset must be UTF-8"
    );
    assert_eq!(
        checks("404.html", &[0xc3]),
        ["text-encoding"],
        "truncated UTF-8"
    );
    assert_eq!(checks("page.html", b"x"), ["path"], "not a template slot");
    let issue = &check_written_file("assets/fonts/a.woff2", b"x")[0];
    assert_eq!(issue.path.as_deref(), Some("assets/fonts/a.woff2"));
}

#[test]
fn a_revision_row_round_trips() {
    let revision = Revision {
        id: ferropress_core::value::ObjectId(7),
        theme_id: "bold".into(),
        number: 3,
        parent: 2,
        source: Source::Fork,
        tree: tree(&[("base.html", b"b")]),
        tree_hash: tree(&[("base.html", b"b")]).hash(),
        base_hash: String::new(),
        changes: Default::default(),
        message: "m".into(),
        created_at: 42,
        author_name: "Ada".into(),
        via_token: "t".into(),
        reverted_to: 0,
        revert_mode: None,
        deploy: None,
        forked_from_theme: "letterpress".into(),
        forked_from: Some(json!({ "theme_id": "letterpress", "number": 0 })),
        resolutions: vec![super::super::ConflictResolution {
            path: "base.html".into(),
            choice: super::super::Choice::TakeTheirs,
            base: "b1".into(),
            sha256: None,
            conflict: None,
        }],
    };
    let fields = revision.fields();
    assert_eq!(
        fields["key"],
        ferropress_core::value::Value::String("bold/3".into())
    );
    assert_eq!(
        fields["deploy"],
        ferropress_core::value::Value::Null,
        "never a JSON null"
    );
    let row = ferropress_core::value::Object {
        type_name: "ThemeRevision".into(),
        id: revision.id,
        fields,
    };
    assert_eq!(Revision::from_row(&row).unwrap(), revision);
}
