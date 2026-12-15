//! Re-running an import after an upgrade: a page an older converter flattened (its
//! columns as plain blocks, its record without a converter version) is converted again
//! into a layout, unless it was edited here since; `reconvert` converts every unchanged
//! entry again; a dry run predicts both.

use super::import_apply::{SAMPLE, apply, by_field, field, site, snapshot, tally};
use super::*;
use crate::import::{EntryKind, Options, Outcome, stamp_for_tests};
use ferropress_core::IMPORT_RECORD_TYPE;
use ferropress_core::import_records;
use ferropress_import::content::CONVERTER_VERSION;
use ferropress_import::wxr::{self, Export};

const COLUMNS: &str = "<!-- wp:columns -->\n<div class=\"wp-block-columns\">\
    <!-- wp:column --><div class=\"wp-block-column\"><!-- wp:paragraph --><p>Left</p><!-- /wp:paragraph --></div><!-- /wp:column -->\
    <!-- wp:column --><div class=\"wp-block-column\"><!-- wp:paragraph --><p>Right</p><!-- /wp:paragraph --></div><!-- /wp:column -->\
    </div>\n<!-- /wp:columns -->";

const SOURCE: &str = "wp:www.example.org";

/// The sample with columns in the About page and in the post "Night train north".
fn with_columns() -> Export {
    let about = "<p>Who we are.</p>\n<!-- /wp:paragraph -->";
    let text = SAMPLE.replacen(about, &format!("{about}\n{COLUMNS}"), 1);
    assert_ne!(text, SAMPLE, "the sample has the About page");
    let night = "]]></content:encoded>";
    let at = text
        .find("<title><![CDATA[Night train north]]></title>")
        .expect("the post");
    let end = at + text[at..].find(night).expect("its body");
    let text = format!("{}\n{COLUMNS}{}", &text[..end], &text[end..]);
    wxr::parse(&text).expect("parses")
}

/// A tree as the converter before 0.9.0 left it: each layout's cells' blocks in its place,
/// spacers gone.
fn flatten(blocks: &serde_json::Value) -> serde_json::Value {
    let mut out = Vec::new();
    for b in blocks.as_array().expect("blocks") {
        match b["kind"]["type"].as_str() {
            Some("layout") => {
                for cell in b["children"].as_array().unwrap() {
                    out.extend(
                        flatten(&cell["children"])
                            .as_array()
                            .unwrap()
                            .iter()
                            .cloned(),
                    );
                }
            }
            Some("spacer") => {}
            _ => {
                let mut b = b.clone();
                b["children"] = flatten(&b["children"]);
                out.push(b);
            }
        }
    }
    serde_json::Value::Array(out)
}

fn has_layout(tree: &Value) -> bool {
    let Value::Json(j) = tree else {
        panic!("a tree: {tree:?}")
    };
    j.to_string().contains("\"type\":\"layout\"")
}

/// Make the entry look as an import before converter versions left it: its body
/// flattened, and its record rewritten without a converter version or codes, stamped
/// with the flattened body (so it counts as unedited).
async fn age(
    store: &Arc<dyn RhypeStore>,
    state: &AppState,
    kind: EntryKind,
    ty: &str,
    wp_id: u64,
    id: u64,
) {
    let tree = field(store, ty, id, "block_tree").await.expect("a body");
    let Value::Json(mut tree) = tree else {
        panic!("a JSON body")
    };
    tree["blocks"] = flatten(&tree["blocks"]);
    let mut patch = FieldMap::new();
    patch.insert("block_tree".to_owned(), Value::Json(tree));
    store
        .update(&TypeName::from(ty), ObjectId(id), patch)
        .await
        .unwrap();
    let stamp = stamp_for_tests(state, kind, id).await;
    let kind_name = if ty == PAGE_TYPE { "page" } else { "post" };
    let key = import_records::record_key(SOURCE, kind_name, &wp_id.to_string());
    let records = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap();
    let r = records.get(&key).expect("the record").clone();
    let ty_rec = TypeName::from(IMPORT_RECORD_TYPE);
    store.delete(&ty_rec, r.id.unwrap()).await.unwrap();
    let mut old = FieldMap::new();
    old.insert("key".to_owned(), Value::String(r.key));
    old.insert("source".to_owned(), Value::String(r.source));
    old.insert("kind".to_owned(), Value::String(r.kind));
    old.insert("target_type".to_owned(), Value::String(r.target_type));
    old.insert("target_id".to_owned(), Value::U64(r.target_id));
    old.insert("fingerprint".to_owned(), Value::String(r.fingerprint));
    old.insert("stamp".to_owned(), Value::String(stamp));
    old.insert("adopted".to_owned(), Value::Bool(false));
    old.insert("imported_at".to_owned(), Value::DateTime(r.imported_at));
    store.create(&ty_rec, old).await.unwrap();
}

/// The site after an import of [`with_columns`], with the About page (and, when
/// `post_too`, the post) aged to an import by the oldest converter. Answers the page's
/// and the post's ids.
async fn upgraded(
    store: &Arc<dyn RhypeStore>,
    state: &AppState,
    who: &crate::admin::AuthedUser,
    post_too: bool,
) -> (u64, u64) {
    apply(state, who, &with_columns(), &Options::default()).await;
    let page = by_field(store, PAGE_TYPE, "slug", "about").await.unwrap();
    let post = by_field(store, POST_TYPE, "slug", "night-train-north")
        .await
        .unwrap();
    assert!(has_layout(
        &field(store, PAGE_TYPE, page, "block_tree").await.unwrap()
    ));
    age(store, state, EntryKind::Page, PAGE_TYPE, 11, page).await;
    if post_too {
        age(store, state, EntryKind::Post, POST_TYPE, 10, post).await;
    }
    assert!(!has_layout(
        &field(store, PAGE_TYPE, page, "block_tree").await.unwrap()
    ));
    (page, post)
}

fn findings<'o>(o: &'o Outcome, code: &str) -> Vec<&'o ferropress_import::report::Finding> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .collect()
}

async fn record(
    store: &Arc<dyn RhypeStore>,
    kind: &str,
    wp_id: u64,
) -> import_records::ImportRecord {
    import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&import_records::record_key(
            SOURCE,
            kind,
            &wp_id.to_string(),
        ))
        .expect("the record")
}

/// Edit the post here, as an author would: its title.
async fn edit_title(store: &Arc<dyn RhypeStore>, ty: &str, id: u64) {
    let mut patch = FieldMap::new();
    patch.insert("title".to_owned(), Value::String("Edited here".to_owned()));
    store
        .update(&TypeName::from(ty), ObjectId(id), patch)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_page_the_oldest_converter_flattened_becomes_a_layout_on_a_re_run() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let (page, post) = upgraded(&store, &state, &who, true).await;
    // The post was edited here since: it stays as it is.
    edit_title(&store, POST_TYPE, post).await;
    let post_before = snapshot(&store, POST_TYPE).await;

    let o = apply(&state, &who, &with_columns(), &Options::default()).await;
    assert!(has_layout(
        &field(&store, PAGE_TYPE, page, "block_tree").await.unwrap()
    ));
    assert_eq!(tally(&o, "page").updated, 1, "{}", o.render_tally());
    let found = findings(&o, "reconverted");
    assert_eq!(found.len(), 1, "{:?}", o.report.findings);
    assert_eq!(found[0].subject.wp_id, Some(11));
    assert_eq!(found[0].level, ferropress_import::report::Level::Note);
    assert!(
        found[0].message.contains("layout_flattened")
            && found[0].message.starts_with("converted again"),
        "{}",
        found[0].message
    );
    let r = record(&store, "page", 11).await;
    assert_eq!(r.converter, CONVERTER_VERSION);
    assert!(!r.lossy_codes.contains(&"layout_flattened".to_owned()));

    // The edited post: untouched, and nothing said about it on the converter's account.
    assert_eq!(snapshot(&store, POST_TYPE).await, post_before);
    assert!(
        !o.report
            .findings
            .iter()
            .any(|f| f.subject.wp_id == Some(10) && f.code == "edited_locally"),
        "{:?}",
        o.report.findings
    );
    assert_eq!(record(&store, "post", 10).await.converter, 0);

    // And a further run writes nothing.
    let records = snapshot(&store, IMPORT_RECORD_TYPE).await;
    let pages = snapshot(&store, PAGE_TYPE).await;
    let again = apply(&state, &who, &with_columns(), &Options::default()).await;
    assert!(!again.wrote(), "{}", again.render_tally());
    assert!(findings(&again, "reconverted").is_empty());
    assert_eq!(snapshot(&store, IMPORT_RECORD_TYPE).await, records);
    assert_eq!(snapshot(&store, PAGE_TYPE).await, pages);
}

#[tokio::test]
async fn a_dry_run_predicts_the_reconversion_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    upgraded(&store, &state, &who, false).await;
    let pages = snapshot(&store, PAGE_TYPE).await;
    let records = snapshot(&store, IMPORT_RECORD_TYPE).await;
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &with_columns(), &dry).await;
    let found = findings(&o, "reconverted");
    assert_eq!(found.len(), 1, "{:?}", o.report.findings);
    assert!(
        found[0].message.starts_with("would be converted again"),
        "{}",
        found[0].message
    );
    assert_eq!(tally(&o, "page").updated, 1);
    assert_eq!(snapshot(&store, PAGE_TYPE).await, pages);
    assert_eq!(snapshot(&store, IMPORT_RECORD_TYPE).await, records);

    // With reconvert, every unchanged post and page is predicted.
    let o = apply(
        &state,
        &who,
        &with_columns(),
        &Options {
            reconvert: true,
            ..dry
        },
    )
    .await;
    let kept = tally(&o, "post").updated + tally(&o, "page").updated;
    assert!(kept > 1, "{}", o.render_tally());
    assert_eq!(
        findings(&o, "reconverted").len(),
        kept,
        "{:?}",
        o.report.findings
    );
    assert_eq!(snapshot(&store, PAGE_TYPE).await, pages);
}

#[tokio::test]
async fn a_record_made_by_0_9_0_is_not_converted_again_on_its_own_account() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &with_columns(), &Options::default()).await;
    let page = by_field(&store, PAGE_TYPE, "slug", "about").await.unwrap();
    // 0.9.0 wrote layouts but no converter version: the record has none, the body is as
    // this converter makes it.
    let r = record(&store, "page", 11).await;
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(0));
    patch.insert("lossy_codes".to_owned(), Value::String(String::new()));
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();
    let before = snapshot(&store, PAGE_TYPE).await;
    let o = apply(&state, &who, &with_columns(), &Options::default()).await;
    assert!(!o.wrote(), "{}", o.render_tally());
    assert!(findings(&o, "reconverted").is_empty());
    assert_eq!(snapshot(&store, PAGE_TYPE).await, before);
    assert!(has_layout(
        &field(&store, PAGE_TYPE, page, "block_tree").await.unwrap()
    ));
}

#[tokio::test]
async fn reconvert_converts_every_unchanged_entry_and_spares_local_edits_unless_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let (page, post) = upgraded(&store, &state, &who, true).await;
    edit_title(&store, POST_TYPE, post).await;
    let reconvert = Options {
        reconvert: true,
        ..Options::default()
    };

    let o = apply(&state, &who, &with_columns(), &reconvert).await;
    assert!(has_layout(
        &field(&store, PAGE_TYPE, page, "block_tree").await.unwrap()
    ));
    // The edited post is reported and left alone.
    let edited = findings(&o, "edited_locally");
    assert_eq!(edited.len(), 1, "{:?}", o.report.findings);
    assert_eq!(edited[0].subject.wp_id, Some(10));
    assert!(
        edited[0].message.starts_with("reconvert was asked for"),
        "{}",
        edited[0].message
    );
    assert!(!has_layout(
        &field(&store, POST_TYPE, post, "block_tree").await.unwrap()
    ));
    // Every other unchanged post and page is converted again, each reported.
    let reconverted = findings(&o, "reconverted");
    let written = tally(&o, "post").updated + tally(&o, "page").updated;
    assert_eq!(reconverted.len(), written, "{}", o.render_tally());
    assert!(tally(&o, "post").updated >= 1, "{}", o.render_tally());
    let about = reconverted
        .iter()
        .find(|f| f.subject.wp_id == Some(11))
        .expect("the page");
    assert!(
        about.message.contains("reconvert was asked for, and")
            && about.message.contains("layout_flattened"),
        "{}",
        about.message
    );
    assert!(
        reconverted
            .iter()
            .filter(|f| f.subject.wp_id != Some(11))
            .all(|f| f.message == "converted again: reconvert was asked for"),
        "{reconverted:?}"
    );

    // With overwrite too, the edited post is converted again.
    let o = apply(
        &state,
        &who,
        &with_columns(),
        &Options {
            overwrite: true,
            ..reconvert
        },
    )
    .await;
    assert!(
        findings(&o, "edited_locally").is_empty(),
        "{:?}",
        o.report.findings
    );
    assert!(has_layout(
        &field(&store, POST_TYPE, post, "block_tree").await.unwrap()
    ));
    assert_eq!(
        record(&store, "post", 10).await.converter,
        CONVERTER_VERSION
    );
}

#[tokio::test]
async fn a_recorded_code_this_converter_no_longer_reports_converts_the_entry_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &with_columns(), &Options::default()).await;
    // As if converter 1 had reported a block it could not import, which this one now can.
    let r = record(&store, "page", 11).await;
    assert_eq!(r.converter, CONVERTER_VERSION);
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(1));
    patch.insert(
        "lossy_codes".to_owned(),
        Value::String("block_unsupported".to_owned()),
    );
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();
    let o = apply(&state, &who, &with_columns(), &Options::default()).await;
    let found = findings(&o, "reconverted");
    assert_eq!(found.len(), 1, "{:?}", o.report.findings);
    assert!(
        found[0]
            .message
            .contains("by converter 1, reported block_unsupported"),
        "{}",
        found[0].message
    );
    assert!(record(&store, "page", 11).await.lossy_codes.is_empty());
}

#[tokio::test]
async fn reconvert_leaves_a_trashed_entry_in_the_trash() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &with_columns(), &Options::default()).await;
    let posts = snapshot(&store, POST_TYPE).await;
    let o = apply(
        &state,
        &who,
        &with_columns(),
        &Options {
            reconvert: true,
            dry_run: true,
            ..Options::default()
        },
    )
    .await;
    // "Old news" (52) was in the WordPress trash, and so is in Ferropress's.
    let trashed = findings(&o, "trashed_not_updated");
    assert_eq!(trashed.len(), 1, "{:?}", o.report.findings);
    assert_eq!(trashed[0].subject.wp_id, Some(52));
    assert!(trashed[0].message.starts_with("reconvert was asked for"));
    assert!(
        findings(&o, "reconverted")
            .iter()
            .all(|f| f.subject.wp_id != Some(52))
    );
    assert_eq!(snapshot(&store, POST_TYPE).await, posts);
}

/// The sample with a tracking pixel inside a sentence of the About page, and an image
/// from another site after it.
fn with_pixel() -> Export {
    let about = "<p>Who we are.</p>\n<!-- /wp:paragraph -->";
    let extra = "\n<!-- wp:paragraph -->\n<p>Buy it <a href=\"https://shop.example.net/b\">here</a>\
        <img src=\"https://ads.example.net/e/ir?t=x-20&amp;o=1\" width=\"1\" height=\"1\" border=\"0\" alt=\"\"> today.</p>\
        \n<!-- /wp:paragraph -->\n<!-- wp:paragraph -->\n<p><img src=\"https://cdn.example.net/cover.jpg\" width=\"300\" height=\"450\" alt=\"Cover\"></p>\n<!-- /wp:paragraph -->";
    let text = SAMPLE.replacen(about, &format!("{about}{extra}"), 1);
    assert_ne!(text, SAMPLE, "the sample has the About page");
    wxr::parse(&text).expect("parses")
}

#[tokio::test]
async fn a_page_with_a_tracking_pixel_made_by_converter_3_is_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let o = apply(&state, &who, &with_pixel(), &Options::default()).await;
    let dropped = findings(&o, "tracking_pixel_dropped");
    assert_eq!(dropped.len(), 1, "{:?}", o.report.findings);
    assert_eq!(dropped[0].subject.wp_id, Some(11));
    // The sentence stays one paragraph, with no link to the pixel and nothing empty.
    let r = record(&store, "page", 11).await;
    let tree = field(&store, PAGE_TYPE, r.target_id, "block_tree")
        .await
        .unwrap();
    let Value::Json(tree) = tree else {
        panic!("a tree: {tree:?}")
    };
    let body = tree.to_string();
    assert!(!body.contains("ads.example.net"), "{body}");
    assert!(body.contains("\"text\":\" today.\""), "{body}");
    assert!(!body.contains("\"runs\":[]"), "{body}");
    // The other external image is still reported: its code alone cannot tell a re-run
    // that converter 3 made the pixel a link.
    assert!(r.lossy_codes.contains(&"external_image".to_owned()));

    // As if converter 3 had imported it: the pixel was an `external_image` then.
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(3));
    let v3: Vec<String> = r
        .lossy_codes
        .iter()
        .filter(|c| *c != "tracking_pixel_dropped")
        .cloned()
        .collect();
    patch.insert("lossy_codes".to_owned(), Value::String(v3.join(",")));
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();
    let o = apply(&state, &who, &with_pixel(), &Options::default()).await;
    let found = findings(&o, "reconverted");
    assert_eq!(found.len(), 1, "{:?}", o.report.findings);
    assert_eq!(found[0].subject.wp_id, Some(11));
    assert!(
        found[0]
            .message
            .contains("by converter 3, reported external_image (for a tracking pixel)"),
        "{}",
        found[0].message
    );
    let r = record(&store, "page", 11).await;
    assert_eq!(r.converter, CONVERTER_VERSION);
    assert!(r.lossy_codes.contains(&"tracking_pixel_dropped".to_owned()));
    // Converted by this converter, the next run finds nothing to do.
    let o = apply(&state, &who, &with_pixel(), &Options::default()).await;
    assert!(
        findings(&o, "reconverted").is_empty(),
        "{:?}",
        o.report.findings
    );
}
