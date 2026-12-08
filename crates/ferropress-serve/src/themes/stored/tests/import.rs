//! Zip import and export (`docs/design/theme-editing.md`, section 9, P3): an archive becomes
//! a validated store-owned theme with an `import` revision 1, and a theme leaves as a zip
//! that imports back to the same tree.

use ferropress_core::SETTING_TYPE;
use ferropress_core::entity::setting::theme_setting_key;
use ferropress_core::theme_audit::{self, ThemeAction};
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::super::{
    At, FileChange, Imported, LocalThemes, Origin, Source, StoredThemeError, Tree, ZipScope,
};
use super::folders::{local, v1};
use super::*;
use crate::themes::archive::{pack, unpack_theme};
use crate::themes::files::ThemeFiles;
use crate::themes::gate::Step;

const IMPORTED: &str = "imported";

/// `files` zipped inside folder `folder`, as a file manager compresses a theme folder.
fn zipped(files: &ThemeFiles, folder: Option<&str>) -> Vec<u8> {
    pack(
        files.paths().map(|p| (p, files.get(p).unwrap())),
        folder,
        "",
    )
    .unwrap()
}

impl Harness {
    async fn import(
        &self,
        archive: Vec<u8>,
        local: &LocalThemes,
    ) -> Result<Imported, StoredThemeError> {
        self.themes
            .import(&self.admin, archive, "", local, &self.site)
            .await
    }
}

fn invalid_field(result: Result<Imported, StoredThemeError>) -> (String, Option<String>) {
    match result {
        Err(StoredThemeError::InvalidInput { message, field, .. }) => (message, field),
        other => panic!("expected invalid_input, got {other:?}"),
    }
}

pub(super) async fn an_archive_becomes_a_store_owned_theme_with_an_import_r1(h: &Harness) {
    let files = theme_files(IMPORTED);
    let imported = h
        .import(zipped(&files, Some("my-theme")), &LocalThemes::default())
        .await
        .expect("import the theme");
    assert_eq!(imported.folder.as_deref(), Some("my-theme"));
    assert_eq!(imported.state.theme_id, IMPORTED);
    assert_eq!(imported.state.origin, Origin::Store);
    assert_eq!((imported.state.head, imported.state.live), (1, 1));
    assert_eq!(imported.state.newest_base, "");
    let r1 = &imported.revision;
    assert_eq!((r1.number, r1.parent, r1.source), (1, 0, Source::Import));
    assert_eq!(r1.base_hash, "");
    assert_eq!(r1.message, "Imported from a zip archive");
    assert_eq!(r1.tree_hash, Tree::of_files(&files).hash());
    assert_eq!(r1.author_name, h.admin.actor().name);

    // The stored tree is the archive's, byte for byte, the binary logo included.
    let stored = h.themes.files_at(IMPORTED, At::Live).await.unwrap();
    assert_eq!(stored, files);
    assert_eq!(stored.get(LOGO), Some(PNG));

    // The import is audited as an import, by its author.
    let rows = theme_audit::list(h.store.as_ref(), IMPORTED).await.unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].action, Some(ThemeAction::Import));
    assert_eq!(rows[0].revision, 1);
}

pub(super) async fn an_import_must_take_a_free_id(h: &Harness) {
    // The built-in's id.
    let builtin = theme_files(DEFAULT_THEME);
    let (message, field) = invalid_field(
        h.import(zipped(&builtin, None), &LocalThemes::default())
            .await,
    );
    assert_eq!(field.as_deref(), Some("theme.toml"));
    assert!(message.contains("built-in"), "{message}");

    // A folder's id on this server.
    let on_disk = v1();
    let (message, _) = invalid_field(h.import(zipped(&on_disk, None), &local(&on_disk)).await);
    assert!(message.contains("folder"), "{message}");

    // A theme that already has a lineage.
    h.start(THEME).await;
    let (message, _) = invalid_field(h.import(zipped(&v1(), None), &LocalThemes::default()).await);
    assert!(message.contains("already exists"), "{message}");
    assert_eq!(
        h.state(THEME).await.head,
        1,
        "the existing theme is untouched"
    );
}

pub(super) async fn an_import_refuses_an_id_still_holding_theme_options(h: &Harness) {
    // Options saved under the id by a theme folder removed before it was ever stored: the
    // imported theme must not inherit them, as a fork must not.
    let fields = FieldMap::from([
        (
            "key".to_owned(),
            Value::String(theme_setting_key(IMPORTED, "accent")),
        ),
        ("value".to_owned(), Value::String("\"#ff0000\"".to_owned())),
        ("autoload".to_owned(), Value::Bool(true)),
    ]);
    h.store
        .create(&TypeName::from(SETTING_TYPE), fields)
        .await
        .unwrap();
    let files = theme_files(IMPORTED);
    let (message, field) = invalid_field(
        h.import(zipped(&files, None), &LocalThemes::default())
            .await,
    );
    assert_eq!(field.as_deref(), Some("theme.toml"));
    assert!(message.contains("theme options"), "{message}");
    assert!(h.themes.state(IMPORTED).await.unwrap().is_none());
}

pub(super) async fn an_import_goes_through_the_whole_gate(h: &Harness) {
    let mut map = theme_files(IMPORTED).into_map();
    map.insert("single.html".into(), b"{% if %}".to_vec());
    let broken = ThemeFiles::new(map).unwrap();
    match h
        .import(zipped(&broken, None), &LocalThemes::default())
        .await
    {
        Err(StoredThemeError::Rejected { report, .. }) => {
            assert!(
                report
                    .errors()
                    .any(|(_, i)| i.path.as_deref() == Some("single.html"))
            );
        }
        other => panic!("expected the gate to refuse it, got {other:?}"),
    }

    // A contract finding blocks a new theme: there is no live tree to have inherited it from.
    let mut map = theme_files(IMPORTED).into_map();
    let home = String::from_utf8(map["home.html"].clone()).unwrap();
    assert!(
        home.contains(" data-fp-rows>"),
        "the example theme's rows hook moved"
    );
    map.insert(
        "home.html".into(),
        home.replace(" data-fp-rows>", ">").into_bytes(),
    );
    let gap = ThemeFiles::new(map).unwrap();
    match h.import(zipped(&gap, None), &LocalThemes::default()).await {
        Err(StoredThemeError::Rejected { report, .. }) => {
            assert!(
                report.errors().any(|(step, _)| step == Step::Contract),
                "{report:#?}"
            );
            assert!(
                !report.issues().any(|(_, i)| i.check == "live-unchecked"),
                "a new theme has no live tree to report on"
            );
        }
        other => panic!("expected the contract to refuse it, got {other:?}"),
    }
    assert!(
        h.themes.state(IMPORTED).await.unwrap().is_none(),
        "nothing stored"
    );
}

pub(super) async fn a_hostile_archive_stores_nothing(h: &Harness) {
    let (_, field) = invalid_field(
        h.import(b"not a zip".to_vec(), &LocalThemes::default())
            .await,
    );
    assert_eq!(field.as_deref(), Some("archive"));
    assert!(h.themes.state(IMPORTED).await.unwrap().is_none());
    assert_eq!(h.blobs.puts(), 0, "no byte was stored");
}

pub(super) async fn a_whole_theme_zip_imports_back_to_the_same_tree(h: &Harness) {
    let files = theme_files(IMPORTED);
    let first = h
        .import(zipped(&files, None), &LocalThemes::default())
        .await
        .unwrap();
    let export = h
        .themes
        .export_zip(IMPORTED, At::Live, ZipScope::Theme)
        .await
        .unwrap();
    assert_eq!(export.tree_hash, first.revision.tree_hash);
    assert_eq!(export.revision, Some(1));
    assert!(export.deleted.is_empty());

    let unpacked = unpack_theme(&export.bytes).unwrap();
    assert_eq!(
        unpacked.folder.as_deref(),
        Some(IMPORTED),
        "the theme's own folder"
    );
    assert_eq!(
        unpacked.files, files,
        "every byte, the binary logo included"
    );

    // On another site, the archive imports to the same tree hash.
    let other = Harness::embedded().await;
    let again = other
        .import(export.bytes.clone(), &LocalThemes::default())
        .await
        .unwrap();
    assert_eq!(again.revision.tree_hash, first.revision.tree_hash);

    // A store-owned theme's changes are its whole tree (its base is the empty tree).
    let changes = h
        .themes
        .export_zip(IMPORTED, At::Live, ZipScope::Changes)
        .await
        .unwrap();
    assert_eq!(changes.paths, export.paths);
}

pub(super) async fn a_changes_zip_holds_the_changed_files_and_lists_deletions(h: &Harness) {
    h.boot(&v1(), None).await;
    h.draft_write("home.html", &edited(THEME, "home.html", 1))
        .await;
    h.draft_write("assets/css/new.css", "p {}\n").await;
    let draft = h.themes.draft(THEME).await.unwrap().unwrap();
    h.themes
        .write_files(
            &h.admin,
            THEME,
            draft.version,
            &[FileChange::Delete {
                path: "assets/css/copy.css".into(),
            }],
        )
        .await
        .unwrap();
    let live = h.publish_draft().await;

    let export = h
        .themes
        .export_zip(THEME, At::Live, ZipScope::Changes)
        .await
        .unwrap();
    assert_eq!(export.paths, ["assets/css/new.css", "home.html"]);
    assert_eq!(export.deleted, ["assets/css/copy.css"]);
    assert_eq!(export.tree_hash, live.tree_hash);
    assert_eq!(export.base_hash, Tree::of_files(&v1()).hash());

    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(export.bytes.as_slice())).unwrap();
    let comment = String::from_utf8(zip.comment().to_vec()).unwrap();
    assert!(comment.contains("scope: changes"), "{comment}");
    assert!(
        comment.contains("deleted: assets/css/copy.css"),
        "{comment}"
    );
    assert!(
        comment.contains(&format!("base: {}", export.base_hash)),
        "{comment}"
    );
    let names: Vec<String> = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    assert_eq!(names, ["bold/assets/css/new.css", "bold/home.html"]);

    // The draft and past revisions export too.
    let r1 = h
        .themes
        .export_zip(THEME, At::Revision(1), ZipScope::Changes)
        .await
        .unwrap();
    assert!(
        r1.paths.is_empty() && r1.deleted.is_empty(),
        "r1 is the base"
    );
    assert!(matches!(
        h.themes.export_zip(THEME, At::Draft, ZipScope::Theme).await,
        Err(StoredThemeError::NotFound(_))
    ));
}
