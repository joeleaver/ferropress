//! The importer's guards: what the importing user may not do is found before anything
//! is written, and a re-run leaves alone the entries of an author deleted here.

use super::import_apply::{SAMPLE, apply, by_field, sample, site, snapshot, tally};
use super::*;
use crate::import::Options;
use ferropress_import::wxr;

/// Ada's entries in the sample: three posts and the page.
const ADAS_ENTRIES: usize = 4;

#[tokio::test]
async fn a_rerun_leaves_the_entries_of_a_deleted_author_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let ada = by_field(&store, USER_TYPE, "email", "ada@example.org")
        .await
        .expect("ada");
    crate::admin::users::service::delete(&state, &who, ada, Some(who.id.0))
        .await
        .expect("ada deleted, her entries the admin's");
    let posts = snapshot(&store, POST_TYPE).await;
    let pages = snapshot(&store, PAGE_TYPE).await;

    // Unchanged, and then changed, in the export: never rewritten, reported as what
    // it is rather than as a local edit.
    let changed = wxr::parse(&SAMPLE.replace("Night train north", "Night train further north"))
        .expect("parses");
    for export in [sample(), changed] {
        let o = apply(&state, &who, &export, &Options::default()).await;
        assert!(!o.wrote(), "{}", o.render_tally());
        assert_eq!(snapshot(&store, POST_TYPE).await, posts);
        assert_eq!(snapshot(&store, PAGE_TYPE).await, pages);
        let deleted = o
            .report
            .findings
            .iter()
            .filter(|f| f.code == "author_deleted")
            .count();
        assert_eq!(deleted, ADAS_ENTRIES, "{}", o.report.render_text());
        assert!(
            !o.report.findings.iter().any(|f| f.code == "edited_locally"),
            "{}",
            o.report.render_text()
        );
        let conflicts = tally(&o, "post").conflicts + tally(&o, "page").conflicts;
        assert_eq!(conflicts, ADAS_ENTRIES, "{}", o.render_tally());
    }

    // `overwrite` brings the author back, and her entries with her.
    let over = Options {
        overwrite: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &sample(), &over).await;
    assert_eq!(tally(&o, "author").created, 1, "{}", o.render_tally());
    let again = by_field(&store, USER_TYPE, "email", "ada@example.org")
        .await
        .expect("ada again");
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let authors: Vec<u64> = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post),
            field: "author".to_owned(),
        })
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    assert_eq!(authors, vec![again]);
}

#[tokio::test]
async fn a_new_entry_by_a_deleted_author_is_the_importing_users() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let ada = by_field(&store, USER_TYPE, "email", "ada@example.org")
        .await
        .expect("ada");
    crate::admin::users::service::delete(&state, &who, ada, Some(who.id.0))
        .await
        .expect("ada deleted");
    // A post of hers the first run did not see: the export's first post, renumbered.
    let more = SAMPLE.replace(
        "<wp:post_id>10</wp:post_id>",
        "<wp:post_id>9010</wp:post_id>",
    );
    let more = more.replace(
        "<wp:post_name><![CDATA[night-train-north]]></wp:post_name>",
        "<wp:post_name><![CDATA[night-train-again]]></wp:post_name>",
    );
    let o = apply(
        &state,
        &who,
        &wxr::parse(&more).unwrap(),
        &Options::default(),
    )
    .await;
    let post = by_field(&store, POST_TYPE, "slug", "night-train-again")
        .await
        .expect("the new post");
    let author = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post),
            field: "author".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(author[0].0, who.id);
    assert!(
        o.report
            .findings
            .iter()
            .any(|f| f.code == "author_deleted" && f.subject.wp_id == Some(9010)),
        "{}",
        o.report.render_text()
    );
}
