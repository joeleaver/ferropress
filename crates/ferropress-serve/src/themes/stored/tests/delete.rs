//! Deleting and restoring a store-owned theme (history, section 11.6): what a delete keeps,
//! what it refuses, what it does to the theme's forks, and a delete racing a publish.

use ferropress_core::SETTING_TYPE;
use ferropress_core::theme_audit::{self, ThemeAction};
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::super::{
    At, ForkRequest, ForkSource, LocalThemes, Side, StoredThemeError, check_new_theme_id,
};
use super::*;

/// Fork the built-in as `new_id`, a store-owned theme.
async fn store_owned(h: &Harness, new_id: &str) {
    fork_of(h, ForkSource::BuiltIn, new_id).await;
}

async fn fork_of(h: &Harness, source: ForkSource<'_>, new_id: &str) {
    h.themes
        .fork(
            &h.admin,
            ForkRequest {
                source,
                new_id,
                name: &format!("The {new_id} theme"),
            },
            &LocalThemes::default(),
            &h.site,
        )
        .await
        .expect("fork");
}

fn none() -> LocalThemes {
    LocalThemes::default()
}

/// The refusal's kind and message.
fn refusal<T: std::fmt::Debug>(r: super::super::Result<T>) -> (&'static str, String) {
    let e = r.expect_err("refused");
    (e.code(), e.to_string())
}

/// The actions of `theme`'s audit rows, oldest first.
async fn actions(h: &Harness, theme: &str) -> Vec<Option<ThemeAction>> {
    theme_audit::list(h.store.as_ref(), theme)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.action)
        .collect()
}

/// Make `theme` the site's active theme (`appearance.theme`).
async fn activate(h: &Harness, theme: &str) {
    h.store
        .create(
            &TypeName::from(SETTING_TYPE),
            FieldMap::from([
                (
                    "key".to_owned(),
                    Value::String("appearance.theme".to_owned()),
                ),
                ("value".to_owned(), Value::String(format!("\"{theme}\""))),
                ("autoload".to_owned(), Value::Bool(true)),
            ]),
        )
        .await
        .unwrap();
}

pub(super) async fn a_deleted_theme_keeps_its_history_and_restores_whole(h: &Harness) {
    store_owned(h, "press").await;
    let draft = h
        .themes
        .write_files(&h.admin, "press", 0, &[write(CSS, "a { color: red }")])
        .await
        .unwrap();
    let before = h.state("press").await;

    let deleted = h
        .themes
        .delete_theme(&h.admin, "press", &none())
        .await
        .unwrap();
    assert!(deleted.deleted_at.is_some());
    assert_eq!(deleted.rev, before.rev + 1);
    assert_eq!(
        h.state("press").await,
        deleted,
        "the answer is what was stored"
    );
    assert_eq!(
        h.themes.deleted_themes().await.unwrap(),
        vec![deleted.clone()]
    );

    // Its history, files and draft are kept and readable.
    assert_eq!(h.themes.revision("press", 1).await.unwrap().number, 1);
    assert!(h.themes.files_at("press", At::Live).await.is_ok());
    assert_eq!(h.themes.draft("press").await.unwrap(), Some(draft.clone()));
    // Every write is refused, and its id stays reserved.
    let refused = h
        .themes
        .write_files(&h.admin, "press", draft.version, &[write(CSS, "b {}")])
        .await;
    assert!(matches!(refused, Err(StoredThemeError::NotFound(ref m)) if m.contains("deleted")));
    let reserved = check_new_theme_id("press", "new_id", &none(), Some(&deleted));
    assert!(format!("{reserved:?}").contains("restored"), "{reserved:?}");
    assert_eq!(
        refusal(h.themes.delete_theme(&h.admin, "press", &none()).await).0,
        "invalid_input",
        "a theme is deleted once"
    );

    let restored = h.themes.restore_theme(&h.admin, "press").await.unwrap();
    assert_eq!(restored.deleted_at, None);
    assert_eq!(restored.rev, before.rev + 2);
    assert_eq!(
        (restored.head, restored.live, &restored.name),
        (before.head, before.live, &before.name)
    );
    assert!(h.themes.deleted_themes().await.unwrap().is_empty());
    assert_eq!(
        h.themes.draft("press").await.unwrap(),
        Some(draft.clone()),
        "the draft comes back as it was"
    );
    h.themes
        .write_files(&h.admin, "press", draft.version, &[write(CSS, "b {}")])
        .await
        .expect("a restored theme takes writes again");

    let audit = actions(h, "press").await;
    assert_eq!(
        audit[audit.len() - 3..],
        [
            Some(ThemeAction::DeleteTheme),
            Some(ThemeAction::RestoreTheme),
            Some(ThemeAction::Write)
        ]
    );
    let rows = theme_audit::list(h.store.as_ref(), "press").await.unwrap();
    let delete_row = rows
        .iter()
        .find(|r| r.action == Some(ThemeAction::DeleteTheme))
        .unwrap();
    assert_eq!(delete_row.author_name, "Ada Admin");
    assert_eq!((delete_row.revision, delete_row.draft), (0, 0));
}

pub(super) async fn delete_refuses_what_it_must_not_hide(h: &Harness) {
    // The built-in.
    let (code, message) = refusal(
        h.themes
            .delete_theme(&h.admin, DEFAULT_THEME, &none())
            .await,
    );
    assert_eq!(code, "invalid_input");
    assert!(message.contains("built-in"), "{message}");
    // A folder on this server with no stored lineage yet, and an unknown id.
    let on_disk = super::folders::local(&theme_files(THEME));
    let (code, message) = refusal(h.themes.delete_theme(&h.admin, THEME, &on_disk).await);
    assert_eq!(code, "invalid_input");
    assert!(message.contains("folder"), "{message}");
    assert_eq!(
        refusal(h.themes.delete_theme(&h.admin, "nobody", &none()).await).0,
        "not_found"
    );
    // A file theme with a stored lineage, even where this server lacks its folder.
    let file_theme = h.start(THEME).await;
    let (code, message) = refusal(h.themes.delete_theme(&h.admin, THEME, &none()).await);
    assert_eq!(code, "invalid_input");
    assert!(message.contains("folder"), "{message}");
    assert_eq!(h.state(THEME).await, file_theme, "nothing is written");
    // The site's active theme, read from the store.
    store_owned(h, "press").await;
    activate(h, "press").await;
    let before = h.state("press").await;
    let (code, message) = refusal(h.themes.delete_theme(&h.admin, "press", &none()).await);
    assert_eq!(code, "invalid_input");
    assert!(message.contains("the site uses"), "{message}");
    assert_eq!(h.state("press").await, before, "nothing is written");
    assert!(
        !actions(h, "press")
            .await
            .contains(&Some(ThemeAction::DeleteTheme))
    );
    // Restore refuses a theme that is not deleted, and an id with no lineage.
    assert_eq!(
        refusal(h.themes.restore_theme(&h.admin, "press").await).0,
        "invalid_input"
    );
    assert_eq!(
        refusal(h.themes.restore_theme(&h.admin, "nobody").await).0,
        "not_found"
    );
}

pub(super) async fn forks_of_a_deleted_theme_are_left_alone(h: &Harness) {
    store_owned(h, "press").await;
    fork_of(
        h,
        ForkSource::Revision {
            theme_id: "press",
            revision: None,
        },
        "press-2",
    )
    .await;
    let child = h.state("press-2").await;
    h.themes
        .delete_theme(&h.admin, "press", &none())
        .await
        .unwrap();

    assert_eq!(h.state("press-2").await, child, "the fork is untouched");
    let up = h.themes.lineage("press-2").await.unwrap();
    let chain: Vec<_> = up
        .ancestors
        .iter()
        .map(|a| (a.theme_id.as_str(), a.deleted))
        .collect();
    assert_eq!(
        chain,
        vec![(DEFAULT_THEME, false), ("press", true)],
        "the deleted source stays in the lineage, marked"
    );
    let diff = h
        .themes
        .diff_across(
            ("press", Side::Tree(At::Revision(1))),
            ("press-2", Side::Tree(At::Live)),
        )
        .await
        .expect("a fork still diffs against its deleted source");
    assert_eq!(diff.files.len(), 1, "only the manifest differs: {diff:?}");
    // A new fork of the deleted source is refused; the fork itself can be deleted too.
    let again = h
        .themes
        .fork(
            &h.admin,
            ForkRequest {
                source: ForkSource::Revision {
                    theme_id: "press",
                    revision: None,
                },
                new_id: "press-3",
                name: "Three",
            },
            &none(),
            &h.site,
        )
        .await;
    assert!(
        matches!(again, Err(StoredThemeError::NotFound(_))),
        "{again:?}"
    );
    h.themes
        .delete_theme(&h.admin, "press-2", &none())
        .await
        .unwrap();
    assert_eq!(h.themes.deleted_themes().await.unwrap().len(), 2);
}

pub(super) async fn a_delete_racing_a_publish_loses_its_guard(h: &Harness) {
    store_owned(h, "press").await;
    let draft = h
        .themes
        .write_files(&h.admin, "press", 0, &[write(CSS, "a { color: red }")])
        .await
        .unwrap();
    let direct = h.direct();
    let ada = h.admin.clone();
    let local = none();
    let mut held = h.interposer.hold_next_transaction();
    let (deleted, ()) = tokio::join!(h.themes.delete_theme(&ada, "press", &local), async {
        held.reached().await;
        direct
            .publish(&h.admin, "press", draft.version, "red", &h.site)
            .await
            .expect("the publish lands first");
        held.resume();
    });
    assert!(
        matches!(deleted, Err(StoredThemeError::Conflict(_))),
        "{deleted:?}"
    );
    let state = h.state("press").await;
    assert_eq!((state.live, state.deleted_at), (2, None));
    assert!(
        !actions(h, "press")
            .await
            .contains(&Some(ThemeAction::DeleteTheme)),
        "the audit row went with the lost delete"
    );
}
