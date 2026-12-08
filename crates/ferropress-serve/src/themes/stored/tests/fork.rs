//! Forks, lineage across themes and diffs across themes (theme-editing design, section 3.7;
//! history, sections 11.5 and 11.6).

use ferropress_core::SETTING_TYPE;
use ferropress_core::theme_audit::{self, ThemeAction};
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::super::{
    At, FileStatus, ForkRequest, ForkSource, LocalThemes, Origin, Side, Source, StoredThemeError,
};
use super::*;
use crate::themes::builtin_files::builtin_files;
use crate::themes::files::MANIFEST;

/// Fork `source` as `new_id` ("The <new_id> fork"), as Ada in the admin.
async fn fork(
    h: &Harness,
    source: ForkSource<'_>,
    new_id: &str,
) -> super::super::Result<super::super::Forked> {
    let name = format!("The {new_id} fork");
    h.themes
        .fork(
            &h.admin,
            ForkRequest {
                source,
                new_id,
                name: &name,
            },
            &LocalThemes::default(),
            &h.site,
        )
        .await
}

fn of(theme_id: &str, revision: Option<u64>) -> ForkSource<'_> {
    ForkSource::Revision { theme_id, revision }
}

/// The manifest of `theme` as of `at`, parsed.
async fn manifest(h: &Harness, theme: &str, at: At) -> toml::Table {
    let bytes = h.themes.read_file(theme, at, MANIFEST).await.unwrap().bytes;
    toml::from_str(std::str::from_utf8(&bytes).unwrap()).unwrap()
}

pub(super) async fn forking_the_built_in_starts_a_store_owned_lineage(h: &Harness) {
    let forked = fork(h, ForkSource::BuiltIn, "press").await.unwrap();
    assert_eq!(forked.state.origin, Origin::Store);
    assert_eq!((forked.state.head, forked.state.live), (1, 1));
    assert_eq!(forked.state.name, "The press fork");
    assert_eq!(
        forked.state.newest_base, "",
        "a store-owned theme has no base"
    );

    let r1 = h.themes.revision("press", 1).await.unwrap();
    assert_eq!(r1, forked.revision);
    assert_eq!(
        (r1.source, r1.parent, r1.base_hash.as_str()),
        (Source::Fork, 0, "")
    );
    assert_eq!(r1.forked_from_theme, DEFAULT_THEME);
    let from = r1.fork_source().unwrap().unwrap();
    assert!(from.is_built_in());
    assert_eq!(from.ferropress_version, env!("CARGO_PKG_VERSION"));
    assert!(r1.message.starts_with("Forked from "), "{}", r1.message);
    assert_eq!(r1.author_name, "Ada Admin");

    // The built-in's templates, byte for byte; only the manifest is the fork's own.
    let builtin = builtin_files();
    let files = h.themes.files_at("press", At::Live).await.unwrap();
    assert_eq!(
        files.paths().collect::<Vec<_>>(),
        builtin.paths().collect::<Vec<_>>()
    );
    for path in builtin.paths().filter(|p| *p != MANIFEST) {
        assert_eq!(files.get(path), builtin.get(path), "{path}");
    }
    let manifest = manifest(h, "press", At::Live).await;
    assert_eq!(manifest["id"].as_str(), Some("press"));
    assert_eq!(manifest["name"].as_str(), Some("The press fork"));

    // The fork is audited as a fork, by its author.
    let rows = theme_audit::list(h.store.as_ref(), "press").await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, Some(ThemeAction::Fork));
    assert_eq!(rows[0].revision, 1);
}

pub(super) async fn forking_a_file_theme_at_an_old_revision_copies_that_revision(h: &Harness) {
    h.start(THEME).await;
    let r2 = h.publish_css("body { color: red; }", &h.admin).await;
    assert_eq!(r2.number, 2);

    let forked = fork(h, of(THEME, Some(1)), "bold-old").await.unwrap();
    let r1 = &forked.revision;
    let from = r1.fork_source().unwrap().unwrap();
    assert_eq!((from.theme_id.as_str(), from.number), (THEME, 1));
    assert_eq!(from.name, "The bold theme");
    assert_eq!(
        from.tree_hash,
        h.themes.revision(THEME, 1).await.unwrap().tree_hash
    );
    assert_eq!(r1.message, "Forked from The bold theme r1");

    // r1's stylesheet, not live's; every file but the manifest is the source revision's.
    let source = h.themes.revision(THEME, 1).await.unwrap().tree;
    for (path, entry) in source.iter().filter(|(p, _)| *p != MANIFEST) {
        assert_eq!(r1.tree.get(path), Some(entry), "{path}");
    }
    assert_eq!(r1.tree.len(), source.len());
    let css = h.themes.read_file("bold-old", At::Live, CSS).await.unwrap();
    assert_eq!(css.bytes, START_CSS);
    // The manifest keeps the source's options and comments, with the new id and name.
    let manifest = manifest(h, "bold-old", At::Live).await;
    assert_eq!(manifest["id"].as_str(), Some("bold-old"));
    assert_eq!(manifest["name"].as_str(), Some("The bold-old fork"));
    assert!(manifest["settings"].get("home_full_posts").is_some());
    // The copy shares the source's blobs.
    assert_eq!(
        h.refs(START_CSS).await,
        Some(3),
        "bold r1 and r2 (copy.css), the fork's r1"
    );

    // Without a revision, the live one.
    let live = fork(h, of(THEME, None), "bold-live").await.unwrap();
    assert_eq!(live.revision.fork_source().unwrap().unwrap().number, 2);

    // The source itself did not move.
    assert_eq!(h.state(THEME).await.live, 2);
}

pub(super) async fn a_fork_edits_and_publishes_with_no_base(h: &Harness) {
    h.start(THEME).await;
    fork(h, of(THEME, None), "bold-2").await.unwrap();
    let draft = h
        .themes
        .write_files(
            &h.agent,
            "bold-2",
            0,
            &[write(CSS, "body { color: teal; }")],
        )
        .await
        .unwrap();
    assert_eq!(draft.from_base, "");
    let published = h
        .themes
        .publish(&h.agent, "bold-2", draft.version, "teal", &h.site)
        .await
        .unwrap();
    let r2 = published.revision;
    assert_eq!((r2.number, r2.parent, r2.source), (2, 1, Source::Mcp));
    assert_eq!(r2.base_hash, "");
    assert_eq!(r2.changes.modified, vec![CSS.to_owned()]);
    let state = h.state("bold-2").await;
    assert_eq!((state.live, state.origin), (2, Origin::Store));
    // Against no base, everything the fork holds is its own.
    let changes = h
        .themes
        .changes_against_base("bold-2", At::Live)
        .await
        .unwrap();
    assert_eq!(changes.added.len(), r2.tree.len());
    // The source is untouched.
    let css = h.themes.read_file(THEME, At::Live, CSS).await.unwrap();
    assert_eq!(css.bytes, START_CSS);
}

pub(super) async fn lineage_follows_forks_up_and_down(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("body { color: red; }", &h.admin).await;
    fork(h, of(THEME, Some(1)), "child").await.unwrap();
    fork(h, of(THEME, Some(2)), "sibling").await.unwrap();
    fork(h, of("child", None), "grandchild").await.unwrap();
    fork(h, ForkSource::BuiltIn, "press").await.unwrap();
    fork(h, of("press", None), "press-2").await.unwrap();
    // A deleted theme stays in the lineage, marked.
    h.patch_state(
        "child",
        FieldMap::from([("deleted_at".to_owned(), Value::DateTime(1))]),
    )
    .await;

    let up = h.themes.lineage("grandchild").await.unwrap();
    let ids: Vec<_> = up
        .ancestors
        .iter()
        .map(|a| (a.theme_id.as_str(), a.revision, a.deleted))
        .collect();
    assert_eq!(ids, vec![(THEME, Some(1), false), ("child", Some(1), true)]);
    assert!(up.descendants.is_empty());

    let down = h.themes.lineage(THEME).await.unwrap();
    assert!(down.ancestors.is_empty(), "a file theme is a root");
    let ids: Vec<_> = down
        .descendants
        .iter()
        .map(|d| {
            (
                d.theme_id.as_str(),
                d.forked_from_theme.as_str(),
                d.forked_from_revision,
                d.depth,
                d.deleted,
            )
        })
        .collect();
    assert_eq!(
        ids,
        vec![
            ("child", THEME, 1, 1, true),
            ("sibling", THEME, 2, 1, false),
            ("grandchild", "child", 1, 2, false),
        ]
    );
    assert!(down.descendants.iter().all(|d| d.store_owned));
    assert_eq!(down.descendants[0].name, "The child fork");

    // The built-in is a root with no state, named and versioned from the fork's record.
    let press = h.themes.lineage("press-2").await.unwrap();
    assert_eq!(press.ancestors.len(), 2);
    let root = &press.ancestors[0];
    assert!(root.built_in && root.revision.is_none());
    assert_eq!(root.theme_id, DEFAULT_THEME);
    assert_eq!(
        root.ferropress_version.as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(!root.name.is_empty());
    let builtin = h.themes.lineage(DEFAULT_THEME).await.unwrap();
    assert!(builtin.ancestors.is_empty());
    let ids: Vec<_> = builtin
        .descendants
        .iter()
        .map(|d| (d.theme_id.as_str(), d.depth))
        .collect();
    assert_eq!(ids, vec![("press", 1), ("press-2", 2)]);
}

pub(super) async fn a_fork_diffs_against_its_source(h: &Harness) {
    h.start(THEME).await;
    fork(h, of(THEME, Some(1)), "bold-2").await.unwrap();
    let draft = h
        .themes
        .write_files(
            &h.admin,
            "bold-2",
            0,
            &[write(CSS, "body { color: teal; }\n")],
        )
        .await
        .unwrap();
    h.themes
        .publish(&h.admin, "bold-2", draft.version, "teal", &h.site)
        .await
        .unwrap();

    let diff = h
        .themes
        .diff_across(
            (THEME, Side::Tree(At::Revision(1))),
            ("bold-2", Side::Tree(At::Live)),
        )
        .await
        .unwrap();
    let changed: Vec<_> = diff
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status))
        .collect();
    assert_eq!(
        changed,
        vec![
            (CSS, FileStatus::Modified),
            (MANIFEST, FileStatus::Modified)
        ]
    );
    let super::super::FileDiffBody::Patch(patch) = &diff.files[0].body else {
        panic!("a stylesheet diffs as text");
    };
    assert!(patch.contains("+body { color: teal; }"), "{patch}");

    // The fork's own r1 against the source revision differs in the manifest only.
    let at_fork = h
        .themes
        .diff_across(
            (THEME, Side::Tree(At::Revision(1))),
            ("bold-2", Side::Tree(At::Revision(1))),
        )
        .await
        .unwrap();
    assert_eq!(at_fork.files.len(), 1);
    assert_eq!(at_fork.files[0].path, MANIFEST);
}

pub(super) async fn a_fork_that_cannot_take_its_id_writes_nothing(h: &Harness) {
    h.start(THEME).await;
    fork(h, of(THEME, None), "bold-2").await.unwrap();
    h.patch_state(
        "bold-2",
        FieldMap::from([("deleted_at".to_owned(), Value::DateTime(1))]),
    )
    .await;
    // Options left under an id by a theme that is gone would not start the fork empty.
    h.store
        .create(
            &TypeName::from(SETTING_TYPE),
            FieldMap::from([
                (
                    "key".to_owned(),
                    Value::String("theme.gone.accent".to_owned()),
                ),
                ("value".to_owned(), Value::String("\"#c33\"".to_owned())),
                ("autoload".to_owned(), Value::Bool(true)),
            ]),
        )
        .await
        .unwrap();
    let before = h.themes.states().await.unwrap().states.len();
    for taken in [THEME, "bold-2", DEFAULT_THEME, "not.an.id", "gone"] {
        match fork(h, of(THEME, None), taken).await {
            Err(StoredThemeError::InvalidInput { field, .. }) => {
                assert_eq!(field.as_deref(), Some("new_id"), "{taken}")
            }
            other => panic!("{taken}: {other:?}"),
        }
    }
    // A deleted source cannot be forked until it is restored; an unknown one is not found.
    for (source, why) in [("bold-2", "deleted"), ("nope", "no stored revisions")] {
        match fork(h, of(source, None), "fresh").await {
            Err(StoredThemeError::NotFound(message)) => {
                assert!(message.contains(why), "{source}: {message}")
            }
            other => panic!("{source}: {other:?}"),
        }
    }
    match fork(h, of(THEME, Some(9)), "fresh").await {
        Err(StoredThemeError::NotFound(_)) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(h.themes.states().await.unwrap().states.len(), before);
    assert!(h.themes.state("fresh").await.unwrap().is_none());
}

pub(super) async fn two_forks_racing_for_one_id_make_one_theme(h: &Harness) {
    h.start(THEME).await;
    let other = h.direct();
    let name = "Racer";
    let request = ForkRequest {
        source: of(THEME, None),
        new_id: "racer",
        name,
    };
    let local = LocalThemes::default();
    let (a, b) = tokio::join!(
        h.themes.fork(&h.admin, request, &local, &h.site),
        other.fork(&h.agent, request, &local, &h.site),
    );
    let outcomes = [a.is_ok(), b.is_ok()];
    assert_eq!(
        outcomes.iter().filter(|ok| **ok).count(),
        1,
        "{a:?} / {b:?}"
    );
    for loser in [a, b].into_iter().filter_map(Result::err) {
        assert!(
            matches!(
                loser,
                StoredThemeError::Conflict(_) | StoredThemeError::InvalidInput { .. }
            ),
            "{loser:?}"
        );
    }
    assert_eq!(h.state("racer").await.head, 1);
}
