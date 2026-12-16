//! The Divi fixture (`ferropress-import/tests/fixtures/divi.wxr`) imported end to end over
//! a real store: a dry run that reports what a real one does and writes nothing; a real
//! run whose front page is its title and a row of three cards, each with a centred
//! heading, the imported picture, a justified paragraph and a button; a re-run that
//! converts nothing again; and an entry an older converter flattened, converted again.

use super::import_apply::{apply, count, site, tally};
use super::import_cards::{kinds, tree};
use super::*;
use crate::import::{Options, Outcome};
use ferropress_core::BlockKind;
use ferropress_core::IMPORT_RECORD_TYPE;
use ferropress_core::import_records;
use ferropress_import::content::CONVERTER_VERSION;
use ferropress_import::wxr::{self, Export};

const DIVI: &str = include_str!("../../../../ferropress-import/tests/fixtures/divi.wxr");
const SOURCE: &str = "wp:divi.example.org";

fn export() -> Export {
    wxr::parse(DIVI).expect("the Divi fixture parses")
}

fn count_of(o: &Outcome, code: &str) -> usize {
    o.report.findings.iter().filter(|f| f.code == code).count()
}

/// What both a dry and a real run report.
fn assert_reported(o: &Outcome) {
    let text = o.report.render_text();
    // The front page: three boxed cards (the built-in theme declares no `card`) and one
    // note of the design dropped; the mixed page: its own design note.
    assert_eq!(count_of(o, "style_dropped"), 3, "{text}");
    assert_eq!(count_of(o, "divi_design_dropped"), 2, "{text}");
    for code in [
        "divi_module_dropped",
        "divi_hidden_dropped",
        "form_found",
        "custom_html_converted",
    ] {
        assert_eq!(count_of(o, code), 1, "{code}: {text}");
    }
    // Only the plain post's plugin shortcode and the one inside a text module.
    assert_eq!(count_of(o, "shortcode_dropped"), 2, "{text}");
}

#[tokio::test]
async fn a_dry_run_reports_the_divi_pages_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &export(), &dry).await;
    assert_reported(&o);
    assert_eq!(tally(&o, "page").created, 2, "{}", o.render_tally());
    for ty in [POST_TYPE, PAGE_TYPE, IMPORT_RECORD_TYPE] {
        assert_eq!(count(&store, ty).await, 0, "{ty}");
    }
}

#[tokio::test]
async fn the_divi_front_page_is_imported_as_a_row_of_cards() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let o = apply(&state, &who, &export(), &Options::default()).await;
    assert_reported(&o);

    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert_eq!(kinds(&home.blocks), ["heading", "paragraph", "layout"]);
    let cards = &home.blocks[2].children;
    assert_eq!(kinds(cards), ["cell", "cell", "cell"]);
    for card in cards {
        assert_eq!(
            kinds(&card.children),
            ["heading", "image", "paragraph", "button"]
        );
        // The picture is the imported media item.
        let BlockKind::Image { media, .. } = &card.children[1].kind else {
            unreachable!()
        };
        assert!(ferropress_core::is_media_token(media), "{media}");
    }
    let html =
        ferropress_render::render(&home, ferropress_render::RenderMode::Publish).into_string();
    assert!(
        html.contains("<h1 class=\"fp-text-center\">Walk the long way round</h1>"),
        "{html}"
    );
    assert!(
        html.contains("<h3 class=\"fp-text-center\">Plan</h3>"),
        "{html}"
    );
    assert!(
        html.contains(
            "<div class=\"fp-button-wrap fp-button-center\"><a class=\"fp-button\" href=\"https://divi.example.org/plan/\">Start planning</a></div>"
        ),
        "{html}"
    );

    let mixed = tree(&store, PAGE_TYPE, "how-we-walk").await;
    assert_eq!(kinds(&mixed.blocks), ["paragraph", "layout", "layout"]);

    // A re-run with nothing changed converts nothing again and writes nothing.
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert_eq!(count_of(&again, "reconverted"), 0);
    assert!(!again.wrote(), "{}", again.render_tally());
}

#[tokio::test]
async fn a_divi_page_an_older_converter_flattened_is_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    // As if converter 7 had imported the front page: each of the builder's shortcodes
    // removed, reported `shortcode_dropped`.
    let key = import_records::record_key(SOURCE, "page", "301");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the record");
    assert_eq!(r.converter, CONVERTER_VERSION);
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(7));
    patch.insert(
        "lossy_codes".to_owned(),
        Value::String("shortcode_dropped".to_owned()),
    );
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();

    let o = apply(&state, &who, &export(), &Options::default()).await;
    let found: Vec<_> = o
        .report
        .findings
        .iter()
        .filter(|f| f.code == "reconverted")
        .collect();
    assert_eq!(found.len(), 1, "{}", o.report.render_text());
    assert_eq!(found[0].subject.wp_id, Some(301));
    assert!(
        found[0]
            .message
            .contains("by converter 7, reported divi_flattened, shortcode_dropped"),
        "{}",
        found[0].message
    );
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert_eq!(count_of(&again, "reconverted"), 0);
    assert!(!again.wrote(), "{}", again.render_tally());
}
