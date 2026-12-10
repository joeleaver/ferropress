//! The import's permission preflight: a user who may not do everything an export
//! needs is told all of it before anything is written, and may choose to import the
//! rest.

use super::import_apply::{apply, by_field, count, sample, site, snapshot, tally};
use super::*;
use crate::admin::AuthedUser;
use crate::import::{Options, Outcome};
use ferropress_core::actor::Credential;
use ferropress_core::role::{Capability, Role};
use ferropress_core::{MENU_TYPE, TERM_TYPE};

/// A user of `role` on the site, as the import's caller.
async fn caller(store: &Arc<dyn RhypeStore>, name: &str, role: Role) -> AuthedUser {
    let id = fixtures::seed_user(store, name, "pw", role.as_str()).await;
    AuthedUser {
        id,
        role,
        username: name.to_owned(),
        display_name: name.to_owned(),
        credential: Credential::Cli,
    }
}

fn denied(o: &Outcome, kind: &str, cap: Capability) -> usize {
    o.not_permitted
        .iter()
        .find(|d| d.kind == kind && d.capability == cap)
        .map_or(0, |d| d.count)
}

#[tokio::test]
async fn an_author_is_told_everything_they_may_not_do_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _) = site(dir.path()).await;
    let writer = caller(&store, "writer", Role::Author).await;
    let users = count(&store, USER_TYPE).await;

    let o = apply(&state, &writer, &sample(), &Options::default()).await;
    assert!(o.stopped, "{}", o.render_tally());
    for ty in [
        POST_TYPE,
        PAGE_TYPE,
        MEDIA_TYPE,
        TERM_TYPE,
        ferropress_core::COMMENT_TYPE,
        REDIRECT_TYPE,
        MENU_TYPE,
        "ImportRecord",
    ] {
        assert_eq!(count(&store, ty).await, 0, "{ty} written");
    }
    assert_eq!(count(&store, USER_TYPE).await, users);
    // Everything, at once: no account, category, alias, comment, menu or redirect.
    assert_eq!(denied(&o, "author", Capability::ManageUsers), 2);
    assert_eq!(denied(&o, "term", Capability::ManageTerms), 3);
    assert_eq!(denied(&o, "media", Capability::ManageRedirects), 2);
    assert!(denied(&o, "comment", Capability::CommentModerate) >= 1);
    assert_eq!(denied(&o, "menu", Capability::ManageMenus), 1);
    assert!(denied(&o, "redirect", Capability::ManageRedirects) >= 3);
    // Their entries become theirs, which they may write and publish.
    assert_eq!(denied(&o, "post", Capability::EditOthersContent), 0);
    assert_eq!(tally(&o, "post").created, 5, "{}", o.render_tally());
    let findings = o
        .report
        .findings
        .iter()
        .filter(|f| f.code == "not_permitted")
        .count();
    let total: usize = o.not_permitted.iter().map(|d| d.count).sum();
    assert_eq!(findings, total);
}

#[tokio::test]
async fn skipping_what_is_not_permitted_imports_the_rest_and_a_rerun_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _) = site(dir.path()).await;
    let writer = caller(&store, "writer", Role::Author).await;
    let skip = Options {
        skip_not_permitted: true,
        ..Options::default()
    };
    let o = apply(&state, &writer, &sample(), &skip).await;
    assert!(!o.stopped);
    assert_eq!(tally(&o, "post").created, 5, "{}", o.render_tally());
    assert_eq!(tally(&o, "page").created, 1, "{}", o.render_tally());
    assert_eq!(tally(&o, "media").created, 2, "{}", o.render_tally());
    assert_eq!(tally(&o, "author").skipped, 2, "{}", o.render_tally());
    assert_eq!(count(&store, TERM_TYPE).await, 0);
    assert_eq!(count(&store, MENU_TYPE).await, 0);
    assert_eq!(count(&store, REDIRECT_TYPE).await, 0);
    assert_eq!(count(&store, ferropress_core::COMMENT_TYPE).await, 0);
    // Every entry is the writer's; the images have no old upload paths.
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let author = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post),
            field: "author".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(author[0].0, writer.id);
    let cat = by_field(&store, MEDIA_TYPE, "alt_text", "A cat on a seat")
        .await
        .expect("the cat");
    let detail = crate::admin::media::service::get(&state, &writer, cat)
        .await
        .unwrap();
    assert!(detail.aliases.is_empty(), "{:?}", detail.aliases);

    let records = snapshot(&store, "ImportRecord").await;
    let posts = snapshot(&store, POST_TYPE).await;
    let again = apply(&state, &writer, &sample(), &skip).await;
    assert!(!again.wrote(), "{}", again.render_tally());
    assert_eq!(snapshot(&store, "ImportRecord").await, records);
    assert_eq!(snapshot(&store, POST_TYPE).await, posts);

    // An administrator's run later brings what the writer could not: the aliases too.
    let admin = caller(&store, "boss", Role::Administrator).await;
    let o = apply(&state, &admin, &sample(), &Options::default()).await;
    assert!(!o.stopped);
    assert_eq!(tally(&o, "media").updated, 2, "{}", o.render_tally());
    let detail = crate::admin::media::service::get(&state, &admin, cat)
        .await
        .unwrap();
    assert!(!detail.aliases.is_empty());
}

#[tokio::test]
async fn a_contributor_may_not_publish_or_upload() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _) = site(dir.path()).await;
    let helper = caller(&store, "helper", Role::Contributor).await;
    let o = apply(&state, &helper, &sample(), &Options::default()).await;
    assert!(o.stopped);
    assert_eq!(denied(&o, "media", Capability::UploadMedia), 2);
    // Its published, scheduled and private entries; drafts it may write.
    assert!(
        denied(&o, "post", Capability::PublishOwnContent) >= 2,
        "{:?}",
        o.not_permitted
    );
    assert_eq!(count(&store, POST_TYPE).await, 0);
}

#[tokio::test]
async fn an_author_rerunning_an_administrators_import_is_refused_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin) = site(dir.path()).await;
    apply(&state, &admin, &sample(), &Options::default()).await;
    let writer = caller(&store, "writer", Role::Author).await;
    let posts = snapshot(&store, POST_TYPE).await;
    let o = apply(&state, &writer, &sample(), &Options::default()).await;
    assert!(!o.stopped, "{:?}", o.not_permitted);
    assert!(o.not_permitted.is_empty());
    assert!(!o.wrote(), "{}", o.render_tally());
    assert_eq!(snapshot(&store, POST_TYPE).await, posts);
}
