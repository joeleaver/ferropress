//! An imported site's comment counts are right from the start: the import brings every
//! comment in with its WordPress status, and the counts the public site reads at boot
//! (`ferropress_serve::load_comment_counts`) count the approved ones, replies included,
//! and never spam. A re-run imports nothing twice, so the count stays put.

use super::import_apply::{apply, by_field, sample, site};
use super::*;
use crate::import::Options;

/// The approved-comment count of the post `slug`, as a server booting over `store` reads it.
async fn count_of(store: &Arc<dyn RhypeStore>, slug: &str) -> u32 {
    let id = by_field(store, POST_TYPE, "slug", slug)
        .await
        .expect("the post");
    ferropress_serve::load_comment_counts(store)
        .await
        .expect("the counts load")
        .counts()
        .post(id)
}

#[tokio::test]
async fn an_imported_post_counts_its_approved_comments() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = sample();
    apply(&state, &who, &export, &Options::default()).await;

    // The sample's night train post has an approved comment, an approved reply to it, a
    // spam comment and a pingback (which the import leaves out).
    assert_eq!(count_of(&store, "night-train-north").await, 2);
    assert_eq!(count_of(&store, "packing-list").await, 0);

    apply(&state, &who, &export, &Options::default()).await;
    assert_eq!(
        count_of(&store, "night-train-north").await,
        2,
        "a re-run counts nothing twice"
    );
}
