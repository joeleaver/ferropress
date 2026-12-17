//! The cards fixture (`ferropress-import/tests/fixtures/cards.wxr`) imported end to end
//! over a real store: a front page of three cards, each with its button, a group of two
//! buttons side by side, and an older post with a lone button, their headings and
//! paragraphs aligned; and a re-run converting again an entry an older converter made a
//! link of a button in, or dropped an alignment or a link's new window from.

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

/// A paragraph's or heading's alignment.
fn text_align(b: &Block) -> Option<&str> {
    match &b.kind {
        BlockKind::Paragraph { align, .. } | BlockKind::Heading { align, .. } => align.as_deref(),
        other => panic!("not text: {other:#?}"),
    }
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
        // A centred title over justified text.
        assert_eq!(text_align(&card.children[0]), Some("center"));
        assert_eq!(text_align(&card.children[2]), Some("justify"));
    }
    assert_eq!(text_align(&home.blocks[1]), Some("right"));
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
    // The built-in theme declares no block styles: each card's look and the outlined red
    // button's (its colour, its block style) are the theme's now, and said so
    // (`import_styles` imports them under a theme that has the styles).
    let dropped = findings(&o, "style_dropped");
    assert_eq!(dropped.len(), 5, "{}", o.report.render_text());
    assert!(dropped.iter().all(|f| f.subject.wp_id == Some(201)));

    let older = tree(&store, POST_TYPE, "an-older-post").await;
    assert_eq!(kinds(&older.blocks), ["paragraph", "paragraph", "button"]);
    // The classic editor's inline styles.
    assert_eq!(text_align(&older.blocks[0]), Some("center"));
    assert_eq!(text_align(&older.blocks[1]), Some("justify"));
    assert_eq!(
        button(&older.blocks[2]),
        (
            "Plan a trip",
            "https://cards.example.org/plan/",
            Some("center"),
            false
        )
    );
    // A link in its text still opens a new window.
    let html =
        ferropress_render::render(&older, ferropress_render::RenderMode::Publish).into_string();
    assert!(
        html.contains(
            "<a href=\"https://editor.example.com/classic\" target=\"_blank\" rel=\"noopener\">classic editor</a>"
        ),
        "{html}"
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
    assert!(
        html.contains("<h3 class=\"fp-text-center\">Plan</h3>"),
        "{html}"
    );
}

#[tokio::test]
async fn an_entry_an_older_converter_made_a_link_of_a_button_in_is_converted_again() {
    // As if converter 4 had imported the older post: its lone button, a link, reported
    // nothing (that converter never said it lost a button, the link's new window, or the alignments).
    let message = reconverted_as_if_by(4).await;
    assert!(
        message.contains(
            "by converter 4, reported button_flattened, link_window_dropped, text_align_dropped"
        ),
        "{message}"
    );
}

#[tokio::test]
async fn an_entry_an_older_converter_dropped_an_alignment_from_is_converted_again() {
    // Converter 5 kept the button, but not the paragraphs' alignment.
    let message = reconverted_as_if_by(5).await;
    assert!(
        message.contains("by converter 5, reported link_window_dropped, text_align_dropped"),
        "{message}"
    );
}

#[tokio::test]
async fn an_entry_an_older_converter_dropped_a_links_new_window_from_is_converted_again() {
    // Converter 8 kept everything but the link's `target="_blank"`.
    let message = reconverted_as_if_by(8).await;
    assert!(
        message.contains("by converter 8, reported link_window_dropped"),
        "{message}"
    );
}

/// Import the fixture, age the older post's record to `converter` (with no codes, as
/// such a converter recorded for it), and import again: the one finding that it was
/// converted again, whose message it answers. A third run converts nothing.
async fn reconverted_as_if_by(converter: u64) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    let key = import_records::record_key(SOURCE, "post", "202");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the record");
    assert_eq!(r.converter, CONVERTER_VERSION);
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(converter));
    patch.insert("lossy_codes".to_owned(), Value::String(String::new()));
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();

    let o = apply(&state, &who, &export(), &Options::default()).await;
    let found = findings(&o, "reconverted");
    assert_eq!(found.len(), 1, "{}", o.report.render_text());
    assert_eq!(found[0].subject.wp_id, Some(202));
    // The front page, recorded by this converter, is left alone.
    let again = apply(&state, &who, &export(), &Options::default()).await;
    assert!(findings(&again, "reconverted").is_empty());
    assert!(!again.wrote(), "{}", again.render_tally());
    found[0].message.clone()
}
