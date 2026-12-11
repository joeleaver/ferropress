//! A save's inline tags when the vocabulary changes between [`plan_terms`] and
//! [`apply_terms`]: a term delete takes only `taxonomy_lock`, so it can land between the
//! two while the save holds `redirect_lock`. Driven step by step (plan, the concurrent
//! write, apply), so the interleaving is the same on every run.

use std::sync::Arc;

use axum::http::StatusCode;
use ferropress_core::redirects::{Destination, MANUAL_FIELD, RedirectOrigin, StoredPaths};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{REDIRECT_TYPE, Status, TERM_TYPE};

use super::NewTermRequest;
use super::terms::{apply_terms, current_terms, plan_terms};
use crate::admin::terms::load_term_rows;
use crate::admin::tests::{boot, seed_post, seed_taxonomy, seed_term};

fn tag(name: &str) -> NewTermRequest {
    NewTermRequest {
        taxonomy: "tag".to_owned(),
        name: name.to_owned(),
    }
}

/// An administrator's redirect from `from`, written straight into the store.
async fn seed_manual_redirect(store: &Arc<dyn RhypeStore>, from: &str, to: &str) {
    let mut fields = StoredPaths {
        from: from.to_owned(),
        to: Destination::Local {
            path: to.to_owned(),
            suffix: String::new(),
        },
    }
    .fields();
    fields.insert("status_code".to_owned(), Value::U32(301));
    fields.insert(MANUAL_FIELD.to_owned(), RedirectOrigin::Manual.stored());
    store
        .create(&TypeName::from(REDIRECT_TYPE), fields)
        .await
        .expect("seed the manual redirect");
}

/// `Alpha` (new) and `Beta` (reusing the existing tag) are planned. Before the save applies
/// them, `Beta` is deleted and an administrator adds a redirect from `/tag/beta`: `Beta`
/// must now be created, at a URL the redirect starts from. The save is refused (409, on
/// `new_terms`) with nothing written: `Alpha`, which comes first, is not created either,
/// and the post's membership is untouched.
#[tokio::test]
async fn a_tag_deleted_after_the_plan_refuses_the_save_before_any_tag_is_written() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let tax = seed_taxonomy(&store, "tag", false, true).await;
    let beta = seed_term(&store, tax, "beta", "Beta", None).await;
    let post = seed_post(&store, "hello", Status::Draft).await;

    let plan = plan_terms(
        &state,
        Some(post),
        &None,
        &Some(vec![tag("Alpha"), tag("Beta")]),
    )
    .await
    .expect("the plan passes: Beta is reused, Alpha's URLs are free")
    .expect("the save has term work");

    // The concurrent writes, between the plan and the apply.
    store
        .delete(&TypeName::from(TERM_TYPE), beta)
        .await
        .expect("delete Beta");
    seed_manual_redirect(&store, "/tag/beta", "/elsewhere").await;

    let err = apply_terms(&state, post, plan)
        .await
        .expect_err("Beta's archive would answer at the redirect's URL");
    let (status, message) = err.status_and_message();
    assert_eq!(status, StatusCode::CONFLICT, "{message}");
    assert!(
        message.contains("/tag/beta"),
        "names the redirect: {message}"
    );

    let rows = load_term_rows(&state, tax).await.expect("read the tags");
    assert!(
        rows.is_empty(),
        "no tag was written, not even Alpha: {:?}",
        rows.values().map(|r| &r.name).collect::<Vec<_>>()
    );
    assert_eq!(
        current_terms(&state, post).await.expect("read membership"),
        Vec::<ObjectId>::new(),
        "the post's membership is untouched"
    );
}

/// The same race with no clash: `Beta`, deleted after the plan, is created again with
/// `Alpha`, and the post gets both.
#[tokio::test]
async fn a_tag_deleted_after_the_plan_is_created_again_when_its_urls_are_free() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let tax = seed_taxonomy(&store, "tag", false, true).await;
    let beta = seed_term(&store, tax, "beta", "Beta", None).await;
    let post = seed_post(&store, "hello", Status::Draft).await;

    let plan = plan_terms(
        &state,
        Some(post),
        &None,
        &Some(vec![tag("Alpha"), tag("Beta")]),
    )
    .await
    .expect("plan")
    .expect("term work");
    store
        .delete(&TypeName::from(TERM_TYPE), beta)
        .await
        .expect("delete Beta");

    apply_terms(&state, post, plan).await.expect("apply");

    let rows = load_term_rows(&state, tax).await.expect("read the tags");
    let mut slugs: Vec<&str> = rows.values().map(|r| r.slug.as_str()).collect();
    slugs.sort_unstable();
    assert_eq!(slugs, ["alpha", "beta"]);
    let mut members = current_terms(&state, post).await.expect("membership");
    members.sort_unstable();
    let mut ids: Vec<ObjectId> = rows.keys().map(|&id| ObjectId(id)).collect();
    ids.sort_unstable();
    assert_eq!(members, ids, "the post has both tags");
}
