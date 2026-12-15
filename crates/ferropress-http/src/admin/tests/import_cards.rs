//! The cards fixture (`ferropress-import/tests/fixtures/cards.wxr`) imported end to end
//! over a real store: a front page of three cards, each with its button, a group of two
//! buttons side by side, and an older post with a lone button; and a re-run converting
//! again an entry an older converter made a link of a button in.

use super::import_apply::{apply, by_field, field, site};
use super::*;
use crate::import::{Options, Outcome};
use ferropress_core::IMPORT_RECORD_TYPE;
use ferropress_core::import_records;
use ferropress_core::{Block, BlockKind, BlockTree};
use ferropress_import::content::CONVERTER_VERSION;
use ferropress_import::wxr::{self, Export};

const CARDS: &str = include_str!("../../../../ferropress-import/tests/fixtures/cards.wxr");
const SOURCE: &str = "wp:cards.example.org";

fn export() -> Export {
    wxr::parse(CARDS).expect("the cards fixture parses")
}

fn findings<'o>(o: &'o Outcome, code: &str) -> Vec<&'o ferropress_import::report::Finding> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .collect()
}

pub(super) async fn tree(store: &Arc<dyn RhypeStore>, ty: &str, slug: &str) -> BlockTree {
    let id = by_field(store, ty, "slug", slug).await.expect("imported");
    let Some(Value::Json(json)) = field(store, ty, id, "block_tree").await else {
        panic!("a block tree")
    };
    BlockTree::from_json_value(json).expect("a stored tree")
}

pub(super) fn kinds(blocks: &[Block]) -> Vec<&'static str> {
    blocks.iter().map(|b| b.kind.type_name()).collect()
}

/// A button's label, link, alignment and new-window flag.
fn button(b: &Block) -> (&str, &str, Option<&str>, bool) {
    let BlockKind::Button {
        label,
        href,
        align,
        new_window,
    } = &b.kind
    else {
        panic!("not a button: {b:#?}")
    };
    (label, href, align.as_deref(), *new_window)
}

#[tokio::test]
async fn the_cards_buttons_are_imported_as_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let o = apply(&state, &who, &export(), &Options::default()).await;

    let home = tree(&store, PAGE_TYPE, "welcome").await;
    assert_eq!(kinds(&home.blocks), ["layout", "heading", "layout"]);
    let cards = &home.blocks[0].children;
    assert_eq!(kinds(cards), ["cell", "cell", "cell"]);
    let expected = [
        ("Start planning", "https://cards.example.org/plan/"),
        ("See the list", "/packing/"),
        ("Write to us", "mailto:hello@cards.example.org"),
    ];
    for (card, (label, href)) in cards.iter().zip(expected) {
        assert_eq!(
            kinds(&card.children),
            ["heading", "image", "paragraph", "button"]
        );
        assert_eq!(
            button(&card.children[3]),
            (label, href, Some("center"), false)
        );
    }
    // The two buttons side by side at the end: a row pushed to the right.
    let row = &home.blocks[2];
    let BlockKind::Layout { justify, .. } = &row.kind else {
        unreachable!()
    };
    assert_eq!(justify.as_deref(), Some("end"));
    assert_eq!(
        button(&row.children[0].children[0]),
        ("Book a call", "/plan/", None, false)
    );
    assert_eq!(
        button(&row.children[1].children[0]),
        ("Open the map", "https://maps.example.com/route", None, true)
    );
    // The outlined red button's own look is the theme's now, and said so.
    let dropped = findings(&o, "style_dropped");
    assert_eq!(dropped.len(), 1, "{}", o.report.render_text());
    assert_eq!(dropped[0].subject.wp_id, Some(201));

    let older = tree(&store, POST_TYPE, "an-older-post").await;
    assert_eq!(kinds(&older.blocks), ["paragraph", "paragraph", "button"]);
    assert_eq!(
        button(&older.blocks[2]),
        (
            "Plan a trip",
            "https://cards.example.org/plan/",
            Some("center"),
            false
        )
    );

    // And the page shows them as buttons.
    let html =
        ferropress_render::render(&home, ferropress_render::RenderMode::Publish).into_string();
    assert!(
        html.contains(
            "<div class=\"fp-button-wrap fp-button-center\"><a class=\"fp-button\" href=\"https://cards.example.org/plan/\">Start planning</a></div>"
        ),
        "{html}"
    );
}

#[tokio::test]
async fn an_entry_an_older_converter_made_a_link_of_a_button_in_is_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    // As if converter 4 had imported the older post: its lone button, a link, reported
    // nothing (that converter never said it lost a button).
    let key = import_records::record_key(SOURCE, "post", "202");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the record");
    assert_eq!(r.converter, CONVERTER_VERSION);
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(4));
    patch.insert("lossy_codes".to_owned(), Value::String(String::new()));
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();

    let o = apply(&state, &who, &export(), &Options::default()).await;
    let found = findings(&o, "reconverted");
    assert_eq!(found.len(), 1, "{}", o.report.render_text());
    assert_eq!(found[0].subject.wp_id, Some(202));
    assert!(
        found[0]
            .message
            .contains("by converter 4, reported button_flattened"),
        "{}",
        found[0].message
    );
    // The front page, recorded by this converter, is left alone.
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(findings(&again, "reconverted").is_empty());
    assert!(!again.wrote(), "{}", again.render_tally());
}
