//! The folio fixture (`ferropress-import/tests/fixtures/folio.wxr`) imported end to end: a
//! front page of two media-and-text blocks becomes two layouts, an unchanged re-run writes
//! nothing, and a page an older converter flattened them in is converted again.

use super::import_apply::{apply, site};
use super::import_cards::{kinds, tree};
use super::*;
use crate::import::{Options, Outcome};
use ferropress_core::{BlockKind, IMPORT_RECORD_TYPE, import_records};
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

#[tokio::test]
async fn the_front_pages_media_and_text_blocks_are_layouts_and_a_re_run_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;

    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert_eq!(kinds(&home.blocks), ["layout", "layout"]);
    let shares: Vec<_> = home
        .blocks
        .iter()
        .map(|layout| match &layout.children[0].kind {
            BlockKind::Cell { size, .. } => size.as_deref(),
            other => panic!("not a cell: {other:#?}"),
        })
        .collect();
    assert_eq!(shares, [Some("15%"), Some("50%")]);
    let html =
        ferropress_render::render(&home, ferropress_render::RenderMode::Publish).into_string();
    assert!(
        html.starts_with(
            "<div class=\"fp-layout\" data-stack=\"narrow\" data-align=\"center\" \
             data-width=\"wide\"><div class=\"fp-cell\" data-size=\"15%\""
        ),
        "{html}"
    );

    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(!again.wrote(), "{}", again.render_tally());
    assert!(messages(&again, "reconverted").is_empty());
}

#[tokio::test]
async fn a_page_converter_9_flattened_them_in_is_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    let key = import_records::record_key(SOURCE, "page", "301");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the record");
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(9));
    patch.insert(
        "lossy_codes".to_owned(),
        Value::String("layout_flattened".to_owned()),
    );
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();

    let o = apply(&state, &who, &export(), &Options::default()).await;
    let found = messages(&o, "reconverted");
    assert_eq!(found.len(), 1, "{}", o.report.render_text());
    for code in [
        "layout_flattened",
        "layout_width_dropped",
        "media_text_flattened",
    ] {
        assert!(found[0].contains(code), "{}", found[0]);
    }
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(!again.wrote(), "{}", again.render_tally());
}
