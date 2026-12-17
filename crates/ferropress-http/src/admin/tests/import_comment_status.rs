//! `<wp:comment_status>` through the import: an entry WordPress closed arrives closed, and
//! a re-run closes one an older Ferropress imported open, unless it was edited here since
//! (then the report says its comments are still open). Opening or closing them here is an
//! edit a later run keeps.

use super::import_apply::{SAMPLE, apply, by_field, site, tally};
use super::*;
use crate::import::Options;
use ferropress_import::wxr;

/// The packing-list post's `<wp:comment_status>` in the sample export (WordPress closed it).
const PACKING_CLOSED: &str = "<wp:comment_status><![CDATA[closed]]></wp:comment_status>\n\t\t<wp:post_name><![CDATA[packing-list]]>";

/// The sample export as an older Ferropress read it: with no comment status on the
/// packing-list post (older builds never read the element, so they stored nothing).
fn as_before() -> String {
    assert!(
        SAMPLE.contains(PACKING_CLOSED),
        "the sample closes the packing list"
    );
    SAMPLE.replace(PACKING_CLOSED, "<wp:post_name><![CDATA[packing-list]]>")
}

/// The stored `comments_open` of the entry `slug` of type `ty`.
async fn open_of(store: &Arc<dyn RhypeStore>, ty: &str, slug: &str) -> Option<Value> {
    let id = by_field(store, ty, "slug", slug).await.expect("the entry");
    store
        .get(&TypeName::from(ty), ObjectId(id))
        .await
        .unwrap()
        .get("comments_open")
        .cloned()
}

async fn set_field(store: &Arc<dyn RhypeStore>, ty: &str, slug: &str, field: &str, v: Value) {
    let id = by_field(store, ty, "slug", slug).await.expect("the entry");
    let mut patch: FieldMap = HashMap::new();
    patch.insert(field.to_owned(), v);
    store
        .update(&TypeName::from(ty), ObjectId(id), patch)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_first_run_closes_what_wordpress_closed() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let sample = wxr::parse(SAMPLE).unwrap();
    apply(&state, &who, &sample, &Options::default()).await;

    assert_eq!(
        open_of(&store, POST_TYPE, "packing-list").await,
        Some(Value::Bool(false))
    );
    assert_eq!(
        open_of(&store, PAGE_TYPE, "about").await,
        Some(Value::Bool(false))
    );
    assert_eq!(
        open_of(&store, POST_TYPE, "night-train-north").await,
        Some(Value::Bool(true))
    );

    // A second run of the same export writes nothing.
    let o = apply(&state, &who, &sample, &Options::default()).await;
    assert_eq!(tally(&o, "post").updated, 0, "{}", o.render_tally());
    assert_eq!(tally(&o, "post").conflicts, 0, "{}", o.render_tally());
}

#[tokio::test]
async fn a_re_run_closes_an_entry_imported_open_before() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(
        &state,
        &who,
        &wxr::parse(&as_before()).unwrap(),
        &Options::default(),
    )
    .await;
    assert_eq!(open_of(&store, POST_TYPE, "packing-list").await, None);

    let o = apply(
        &state,
        &who,
        &wxr::parse(SAMPLE).unwrap(),
        &Options::default(),
    )
    .await;
    assert_eq!(
        tally(&o, "post").updated,
        1,
        "only the closed post: {}",
        o.render_tally()
    );
    assert_eq!(tally(&o, "post").conflicts, 0, "{}", o.render_tally());
    assert_eq!(
        open_of(&store, POST_TYPE, "packing-list").await,
        Some(Value::Bool(false))
    );
    assert!(
        !o.report
            .findings
            .iter()
            .any(|f| f.code == "comments_left_open"),
        "{:#?}",
        o.report.findings
    );
}

#[tokio::test]
async fn an_entry_edited_here_stays_open_and_the_report_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(
        &state,
        &who,
        &wxr::parse(&as_before()).unwrap(),
        &Options::default(),
    )
    .await;
    set_field(
        &store,
        POST_TYPE,
        "packing-list",
        "title",
        Value::String("Mine".into()),
    )
    .await;

    let sample = wxr::parse(SAMPLE).unwrap();
    let o = apply(&state, &who, &sample, &Options::default()).await;
    assert_eq!(tally(&o, "post").conflicts, 1, "{}", o.render_tally());
    let codes: Vec<&str> = o.report.findings.iter().map(|f| f.code).collect();
    assert!(codes.contains(&"edited_locally"), "{codes:?}");
    assert!(codes.contains(&"comments_left_open"), "{codes:?}");
    assert_eq!(
        open_of(&store, POST_TYPE, "packing-list").await,
        None,
        "left as it is"
    );

    // --overwrite takes the export's version, comments closed.
    let overwrite = Options {
        overwrite: true,
        ..Options::default()
    };
    apply(&state, &who, &sample, &overwrite).await;
    assert_eq!(
        open_of(&store, POST_TYPE, "packing-list").await,
        Some(Value::Bool(false))
    );
}

#[tokio::test]
async fn comments_reopened_here_stay_open() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let sample = wxr::parse(SAMPLE).unwrap();
    apply(&state, &who, &sample, &Options::default()).await;
    set_field(
        &store,
        POST_TYPE,
        "packing-list",
        "comments_open",
        Value::Bool(true),
    )
    .await;

    // An unchanged run keeps the entry.
    let o = apply(&state, &who, &sample, &Options::default()).await;
    assert_eq!(tally(&o, "post").updated, 0, "{}", o.render_tally());
    assert_eq!(
        open_of(&store, POST_TYPE, "packing-list").await,
        Some(Value::Bool(true))
    );

    // A changed source finds the reopening an edit: a conflict, and still open.
    let changed =
        wxr::parse(&SAMPLE.replace("Packing list (classic)", "Packing list, revised")).unwrap();
    let o = apply(&state, &who, &changed, &Options::default()).await;
    assert_eq!(tally(&o, "post").conflicts, 1, "{}", o.render_tally());
    assert_eq!(
        open_of(&store, POST_TYPE, "packing-list").await,
        Some(Value::Bool(true))
    );
}
