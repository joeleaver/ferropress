//! Forms in an export: a Jetpack contact form, a Contact Form 7 shortcode and the Contact
//! Form 7 form's own definition are each reported once as `form_found` (naming the post
//! that holds it and the plugin that made it), in a dry run and in a real one; nothing of
//! a form is imported, and the posts around them are.

use super::import_apply::{apply, by_field, count, field, site, tally};
use super::*;
use crate::import::{Options, Outcome};
use ferropress_core::IMPORT_RECORD_TYPE;
use ferropress_core::import_records;
use ferropress_import::report::{FORM_FOUND, Finding, Level};
use ferropress_import::wxr::{self, Export};

const FORMS: &str = include_str!("../../../../ferropress-import/tests/fixtures/forms.wxr");
const SOURCE: &str = "wp:forms.example.org";

fn export() -> Export {
    wxr::parse(FORMS).expect("the forms fixture parses")
}

fn forms(o: &Outcome) -> Vec<&Finding> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == FORM_FOUND)
        .collect()
}

/// The three forms, each once (in id order), by the object that holds it and the plugin that made it.
fn assert_forms_reported(o: &Outcome) {
    let mut found = forms(o);
    found.sort_by_key(|f| f.subject.wp_id);
    let summary: Vec<_> = found
        .iter()
        .map(|f| (f.subject.kind.as_str(), f.subject.wp_id, f.level))
        .collect();
    assert_eq!(
        summary,
        [
            ("page", Some(101), Level::Warning),
            ("post", Some(102), Level::Warning),
            ("wpcf7_contact_form", Some(103), Level::Warning),
        ],
        "{}",
        o.report.render_text()
    );
    assert_eq!(found[0].subject.label, "Contact");
    assert!(
        found[0].message.starts_with(
            "a form made by Contact Form 7 (id \"a1b2c3d\", \"Contact form 1\"), form 1 of this body"
        ),
        "{}",
        found[0].message
    );
    assert_eq!(
        found[0].detail.as_deref(),
        Some("[contact-form-7 id=\"a1b2c3d\" title=\"Contact form 1\"]")
    );
    assert_eq!(found[1].subject.label, "Say hello");
    assert!(
        found[1]
            .message
            .starts_with("a form made by Jetpack, form 1 of this body"),
        "{}",
        found[1].message
    );
    assert!(
        found[1]
            .detail
            .as_deref()
            .is_some_and(|d| d.starts_with("<!-- wp:jetpack/contact-form")),
        "{:?}",
        found[1].detail
    );
    assert_eq!(found[2].subject.label, "Contact form 1");
    assert!(
        found[2]
            .message
            .starts_with("a form made by Contact Form 7")
    );
    // Each form under its own code alone: none of the pieces' old codes.
    for code in [
        "shortcode_dropped",
        "shortcode_kept_as_text",
        "block_from_html",
        "block_unsupported",
        "element_dropped",
        "post_type_skipped",
    ] {
        assert!(
            o.report.findings.iter().all(|f| f.code != code),
            "{code}: {}",
            o.report.render_text()
        );
    }
    let text = o.report.render_text();
    assert!(
        text.contains("Forms to rebuild (not imported) — 3"),
        "{text}"
    );
}

#[tokio::test]
async fn a_dry_run_reports_each_form_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &export(), &dry).await;
    assert_forms_reported(&o);
    assert_eq!(tally(&o, "post").created, 2, "{}", o.render_tally());
    assert_eq!(tally(&o, "page").created, 1, "{}", o.render_tally());
    for ty in [POST_TYPE, PAGE_TYPE, IMPORT_RECORD_TYPE] {
        assert_eq!(count(&store, ty).await, 0, "{ty}");
    }
}

#[tokio::test]
async fn a_real_run_reports_each_form_and_imports_the_posts_without_them() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let o = apply(&state, &who, &export(), &Options::default()).await;
    assert_forms_reported(&o);
    assert_eq!(
        o.report.count(Level::Error),
        0,
        "{}",
        o.report.render_text()
    );
    assert_eq!(count(&store, POST_TYPE).await, 2);
    assert_eq!(count(&store, PAGE_TYPE).await, 1);
    let body = |tree: Option<Value>| match tree {
        Some(Value::Json(j)) => j.to_string(),
        other => panic!("a body: {other:?}"),
    };
    let page = by_field(&store, PAGE_TYPE, "slug", "contact")
        .await
        .unwrap();
    let page = body(field(&store, PAGE_TYPE, page, "block_tree").await);
    assert!(
        page.contains("Write to us.") && page.contains("within a day"),
        "{page}"
    );
    assert!(!page.contains("contact-form"), "{page}");
    let post = by_field(&store, POST_TYPE, "slug", "say-hello")
        .await
        .unwrap();
    let post = body(field(&store, POST_TYPE, post, "block_tree").await);
    assert!(
        post.contains("Leave us a note.") && post.contains("Thank you."),
        "{post}"
    );
    assert!(!post.contains("Send") && !post.contains("form"), "{post}");
    // The record keeps the code, for a later converter that maps forms to judge by.
    let records = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap();
    let key = import_records::record_key(SOURCE, "page", "101");
    assert_eq!(records[&key].lossy_codes, [FORM_FOUND]);
}

#[tokio::test]
async fn a_re_run_does_not_reconvert_a_form_an_older_converter_named_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export(), &Options::default()).await;
    // As converter 1 recorded the page: its form shortcode under `shortcode_dropped`.
    let key = import_records::record_key(SOURCE, "page", "101");
    let r = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .remove(&key)
        .expect("the page's record");
    let mut patch = FieldMap::new();
    patch.insert("converter".to_owned(), Value::U64(1));
    patch.insert(
        "lossy_codes".to_owned(),
        Value::String("shortcode_dropped".to_owned()),
    );
    store
        .update(&TypeName::from(IMPORT_RECORD_TYPE), r.id.unwrap(), patch)
        .await
        .unwrap();
    let o = apply(&state, &who, &export(), &Options::default()).await;
    assert!(
        o.report.findings.iter().all(|f| f.code != "reconverted"),
        "the same loss under a new name is not a better conversion: {}",
        o.report.render_text()
    );
    assert_eq!(tally(&o, "page").unchanged, 1, "{}", o.render_tally());
}
