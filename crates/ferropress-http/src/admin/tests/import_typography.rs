//! The typography default an import sets: a site that has never stored
//! `formatting.texturize` shows its quotes curled once WordPress content is imported, and
//! says so (`typography_curled`); a stored choice, off included, is never changed; a dry
//! run says what a real run would do and stores nothing.

use super::import_apply::{apply, sample, site};
use super::*;
use crate::admin::settings::service as settings;
use crate::import::{Options, Outcome};
use ferropress_core::typography::TEXTURIZE_SETTING_KEY;
use ferropress_import::report::Level;
use serde_json::json;

/// The stored typography setting, if any (the defaults overlay would hide its absence).
async fn stored(store: &Arc<dyn RhypeStore>) -> Option<bool> {
    let is_stored = ferropress_core::typography::is_stored(store.as_ref())
        .await
        .expect("read the setting");
    if !is_stored {
        return None;
    }
    ferropress_serve::load_values(store)
        .await
        .expect("settings")
        .get(TEXTURIZE_SETTING_KEY)
        .and_then(serde_json::Value::as_bool)
}

/// The messages of the `typography_curled` findings, each checked to be a site Note.
fn curled(o: &Outcome) -> Vec<&str> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == "typography_curled")
        .inspect(|f| assert_eq!(f.level, Level::Note))
        .map(|f| f.message.as_str())
        .collect()
}

#[tokio::test]
async fn an_import_turns_curling_on_once_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    assert_eq!(stored(&store).await, None);

    let out = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(stored(&store).await, Some(true));
    let notes = curled(&out);
    assert_eq!(notes.len(), 1, "{:?}", out.report.findings);
    assert!(notes[0].contains("Typography"), "{}", notes[0]);

    let again = apply(&state, &who, &sample(), &Options::default()).await;
    assert!(curled(&again).is_empty(), "already on: nothing to say");
    assert_eq!(stored(&store).await, Some(true));
}

#[tokio::test]
async fn an_import_leaves_a_stored_choice_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let mut values = serde_json::Map::new();
    values.insert(TEXTURIZE_SETTING_KEY.to_owned(), json!(false));
    settings::put(&state, &who, &values)
        .await
        .expect("the owner turns it off");
    assert_eq!(stored(&store).await, Some(false));

    let out = apply(&state, &who, &sample(), &Options::default()).await;
    assert!(curled(&out).is_empty());
    assert_eq!(stored(&store).await, Some(false));
}

/// The admin's Settings form sends every field. Saved before an import, its Typography
/// field holds the default (off), which the owner never chose: it stays unset, so the
/// import still turns curling on.
#[tokio::test]
async fn a_settings_save_before_an_import_does_not_keep_curling_off() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let mut form = settings::get(&state, &who).await.expect("the form").values;
    form.insert("site.title".to_owned(), json!("Moved from WordPress"));
    settings::put(&state, &who, &form)
        .await
        .expect("the whole form saves");
    assert_eq!(stored(&store).await, None, "a default is not a choice");

    let out = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(curled(&out).len(), 1, "{:?}", out.report.findings);
    assert_eq!(stored(&store).await, Some(true));
}

#[tokio::test]
async fn a_dry_run_says_it_would_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };

    let out = apply(&state, &who, &sample(), &dry).await;
    let notes = curled(&out);
    assert_eq!(notes.len(), 1, "{:?}", out.report.findings);
    assert!(notes[0].starts_with("would be turned on"), "{}", notes[0]);
    assert_eq!(stored(&store).await, None);
}
