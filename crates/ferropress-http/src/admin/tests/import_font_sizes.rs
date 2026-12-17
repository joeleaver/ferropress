//! The folio fixture imported under a theme that declares `medium` and `x-large`: its
//! paragraphs and headings keep the sizes the theme has, the others are reported, and a
//! re-run converts again a page whose sizes an older converter, or an older theme, lost.

use super::block_styles::styled_theme;
use super::import_apply::{apply, site};
use super::import_cards::tree;
use super::*;
use crate::import::{Options, Outcome};
use ferropress_core::{Block, BlockKind, IMPORT_RECORD_TYPE, import_records};
use ferropress_import::wxr::{self, Export};

const FOLIO: &str = include_str!("../../../../ferropress-import/tests/fixtures/folio.wxr");
const SOURCE: &str = "wp:folio.example.org";

fn export() -> Export {
    wxr::parse(FOLIO).expect("the folio fixture parses")
}

fn messages<'o>(o: &'o Outcome, code: &str) -> Vec<&'o str> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .map(|f| f.message.as_str())
        .collect()
}

/// The sizes kept in `blocks`, at any depth.
fn sizes(blocks: &[Block]) -> Vec<&str> {
    blocks
        .iter()
        .flat_map(|b| {
            let own = match &b.kind {
                BlockKind::Paragraph { font_size, .. } | BlockKind::Heading { font_size, .. } => {
                    font_size.as_deref()
                }
                _ => None,
            };
            own.into_iter().chain(sizes(&b.children))
        })
        .collect()
}

#[tokio::test]
async fn the_themes_sizes_are_kept_and_the_others_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let state = AppState {
        theme: styled_theme(dir.path()),
        ..state
    };
    let o = apply(&state, &who, &export(), &Options::default()).await;
    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert_eq!(sizes(&home.blocks), ["medium"; 3]);
    let html =
        ferropress_render::render(&home, ferropress_render::RenderMode::Publish).into_string();
    assert!(html.contains("<p class=\"fp-size-medium\">"), "{html}");

    let page = tree(&store, PAGE_TYPE, "type-sizes").await;
    assert_eq!(sizes(&page.blocks), ["x-large"]);
    // `large`, `small` and `huge` the theme doesn't declare, and the 22px.
    let dropped = messages(&o, "font_size_dropped");
    assert_eq!(dropped.len(), 4, "{}", o.report.render_text());

    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(!again.wrote(), "{}", again.render_tally());
}

#[tokio::test]
async fn a_page_converter_10_dropped_its_sizes_from_is_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let state = AppState {
        theme: styled_theme(dir.path()),
        ..state
    };
    apply(&state, &who, &export(), &Options::default()).await;
    let key = import_records::record_key(SOURCE, "page", "301");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the record");
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(10));
    patch.insert("lossy_codes".to_owned(), Value::String(String::new()));
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();

    let o = apply(&state, &who, &export(), &Options::default()).await;
    let found = messages(&o, "reconverted");
    assert_eq!(found.len(), 1, "{}", o.report.render_text());
    assert!(found[0].contains("reported font_size_lost"), "{}", found[0]);
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(!again.wrote(), "{}", again.render_tally());
}

#[tokio::test]
async fn a_theme_that_declares_the_sizes_later_gets_them_on_a_re_run() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert!(sizes(&home.blocks).is_empty());

    let state = AppState {
        theme: styled_theme(dir.path()),
        ..state
    };
    apply(&state, &who, &export(), &Options::default()).await;
    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert_eq!(sizes(&home.blocks), ["medium"; 3]);
}
