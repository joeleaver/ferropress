//! The cards fixture imported under a theme that declares `card` and `outline`: each
//! decorated column becomes a cell wearing `card`, the outlined button wears `outline`,
//! and a re-run converts again a page an older converter dropped those looks from.

use super::block_styles::styled_theme;
use super::import_apply::{apply, site};
use super::import_cards::tree;
use super::*;
use crate::admin::AuthedUser;
use crate::import::{Options, Outcome};
use ferropress_core::{IMPORT_RECORD_TYPE, import_records};
use ferropress_import::wxr::{self, Export};

const CARDS: &str = include_str!("../../../../ferropress-import/tests/fixtures/cards.wxr");
const SOURCE: &str = "wp:cards.example.org";

fn export() -> Export {
    wxr::parse(CARDS).expect("the cards fixture parses")
}

fn messages<'o>(o: &'o Outcome, code: &str) -> Vec<&'o str> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .map(|f| f.message.as_str())
        .collect()
}

/// A site whose active theme is `styled`.
async fn styled_site(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, AuthedUser) {
    let (store, state, who) = site(dir).await;
    let theme = styled_theme(dir);
    (store, AppState { theme, ..state }, who)
}

#[tokio::test]
async fn the_cards_wear_the_themes_styles() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = styled_site(dir.path()).await;
    let o = apply(&state, &who, &export(), &Options::default()).await;

    let home = tree(&store, PAGE_TYPE, "welcome").await;
    let cards = &home.blocks[0].children;
    let styles: Vec<Option<&str>> = cards.iter().map(|c| c.style.as_deref()).collect();
    assert_eq!(styles, [Some("card"); 3]);
    // The layout itself is not decorated, so wears none.
    assert_eq!(home.blocks[0].style, None);
    // The second card's outlined red button: its block style is kept, its colour not.
    let outlined = &cards[1].children[3];
    assert_eq!(outlined.style.as_deref(), Some("outline"));
    assert_eq!(cards[0].children[3].style, None);
    let dropped = messages(&o, "style_dropped");
    assert_eq!(dropped.len(), 1, "{}", o.report.render_text());
    assert!(dropped[0].contains("colours or width"), "{}", dropped[0]);
}

#[tokio::test]
async fn under_a_theme_with_no_styles_each_cards_look_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let o = apply(&state, &who, &export(), &Options::default()).await;
    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert!(home.blocks[0].children.iter().all(|c| c.style.is_none()));
    let dropped = messages(&o, "style_dropped");
    let cells = dropped
        .iter()
        .filter(|m| m.starts_with("a column block's look"))
        .count();
    assert_eq!(cells, 3, "{}", o.report.render_text());
    assert!(
        dropped
            .iter()
            .any(|m| m.contains("its block style \"outline\"")),
        "{}",
        o.report.render_text()
    );
}

#[tokio::test]
async fn a_page_an_older_converter_dropped_a_look_from_is_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = styled_site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    // As if converter 6 had imported the front page: the cards' looks dropped unsaid.
    let key = import_records::record_key(SOURCE, "page", "201");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the record");
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(6));
    patch.insert("lossy_codes".to_owned(), Value::String(String::new()));
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();

    let o = apply(&state, &who, &export(), &Options::default()).await;
    let found = messages(&o, "reconverted");
    assert_eq!(found.len(), 1, "{}", o.report.render_text());
    assert!(found[0].contains("reported style_lost"), "{}", found[0]);
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(messages(&again, "reconverted").is_empty());
}
