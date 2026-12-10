//! Applying a WordPress export end to end over a real store: what each step makes,
//! that a second run writes nothing, a dry run, a changed source, a local edit (a
//! conflict, or replaced with `overwrite`), and authors matched by email.

use super::*;
use crate::admin::AuthedUser;
use crate::admin::media::service as media;
use crate::admin::redirects::service as redirects;
use crate::import::{self, MediaSource, Options, Outcome};
use ferropress_core::actor::Credential;
use ferropress_core::role::Role;
use ferropress_import::wxr::{self, Export};

const SAMPLE: &str = include_str!("../../../../ferropress-import/tests/fixtures/sample.wxr");

/// Every file is the same tiny PNG.
struct Png;

impl MediaSource for Png {
    async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Ok(super::media::tiny_png())
    }
}

async fn site(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, AuthedUser) {
    let (store, state) = harness::boot(dir);
    ferropress_core::seed::provision_defaults(store.as_ref())
        .await
        .expect("provision the default taxonomies");
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);
    let admin = fixtures::seed_user(&store, "admin", "pw", "administrator").await;
    let who = AuthedUser {
        id: admin,
        role: Role::Administrator,
        username: "admin".to_owned(),
        display_name: "Admin".to_owned(),
        credential: Credential::Cli,
    };
    (store, state, who)
}

fn sample() -> Export {
    wxr::parse(SAMPLE).expect("the sample parses")
}

async fn apply(state: &AppState, who: &AuthedUser, export: &Export, opts: &Options) -> Outcome {
    import::apply(state, who, export, opts, &Png)
        .await
        .expect("the import runs")
}

fn tally(o: &Outcome, kind: &str) -> import::Tally {
    o.tally.get(kind).cloned().unwrap_or_default()
}

async fn count(store: &Arc<dyn RhypeStore>, ty: &str) -> usize {
    store.scan(&TypeName::from(ty)).await.expect("scan").len()
}

async fn by_field(store: &Arc<dyn RhypeStore>, ty: &str, field: &str, value: &str) -> Option<u64> {
    store
        .scan(&TypeName::from(ty))
        .await
        .expect("scan")
        .into_iter()
        .find(|o| o.get(field) == Some(&Value::String(value.to_owned())))
        .map(|o| o.id.0)
}

#[tokio::test]
async fn an_export_is_imported_and_a_second_run_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = sample();
    let first = apply(&state, &who, &export, &Options::default()).await;
    let errors: Vec<_> = first
        .report
        .findings
        .iter()
        .filter(|f| f.level == ferropress_import::report::Level::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");

    // Authors: ada and bo, new accounts.
    assert_eq!(
        tally(&first, "author").created,
        2,
        "{}",
        first.render_tally()
    );
    let ada = by_field(&store, USER_TYPE, "email", "ada@example.org")
        .await
        .expect("ada's account");
    // Terms: travel > trains, and the tag.
    assert_eq!(tally(&first, "term").created, 3, "{}", first.render_tally());
    // Media: both images, with their old upload URLs as aliases.
    assert_eq!(
        tally(&first, "media").created,
        2,
        "{}",
        first.render_tally()
    );
    // Posts: published, classic, draft, private (password), trashed; the page.
    assert_eq!(tally(&first, "post").created, 5, "{}", first.render_tally());
    assert_eq!(tally(&first, "page").created, 1, "{}", first.render_tally());
    assert_eq!(tally(&first, "menu").created, 1, "{}", first.render_tally());
    assert!(
        tally(&first, "comment").created >= 1,
        "{}",
        first.render_tally()
    );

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
        .expect("author")
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    assert_eq!(authors, vec![ada]);
    let trashed = by_field(&store, POST_TYPE, "slug", "old-news")
        .await
        .expect("the trashed post");
    let obj = store
        .get(&TypeName::from(POST_TYPE), ObjectId(trashed))
        .await
        .unwrap();
    assert_eq!(
        obj.get("status"),
        Some(&Value::String("trashed".to_owned()))
    );

    let rows = redirects::list(&state, &who).await.expect("redirects");
    let has = |from: &str, to: &str| rows.iter().any(|r| r.from_path == from && r.to_path == to);
    assert!(
        has("/2024/03/05/night-train-north", "/night-train-north"),
        "{rows:#?}"
    );
    assert!(
        has("/2024/03/05/sleeper-train", "/night-train-north"),
        "{rows:#?}"
    );
    assert!(
        has("/2023/11/20/packing-list", "/packing-list"),
        "{rows:#?}"
    );

    let cat = by_field(&store, MEDIA_TYPE, "alt_text", "A cat on a seat")
        .await
        .expect("the cat image");
    let detail = media::get(&state, &who, cat).await.expect("cat");
    for alias in [
        "/wp-content/uploads/2024/03/cat-scaled.jpg",
        "/wp-content/uploads/2024/03/cat-150x150.jpg",
        "/wp-content/uploads/2024/03/cat.jpg",
    ] {
        assert!(
            detail.aliases.iter().any(|a| a == alias),
            "{:?}",
            detail.aliases
        );
    }

    let posts_before = count(&store, POST_TYPE).await;
    let second = apply(&state, &who, &export, &Options::default()).await;
    assert!(!second.wrote(), "{}", second.render_tally());
    assert_eq!(count(&store, POST_TYPE).await, posts_before);
    assert_eq!(
        tally(&second, "post").unchanged,
        5,
        "{}",
        second.render_tally()
    );
    assert_eq!(tally(&second, "comment").created, 0);
}

#[tokio::test]
async fn a_dry_run_reports_everything_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let users = count(&store, USER_TYPE).await;
    let dry = Options {
        dry_run: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &sample(), &dry).await;
    assert_eq!(tally(&o, "post").created, 5, "{}", o.render_tally());
    assert_eq!(tally(&o, "media").created, 2, "{}", o.render_tally());
    for ty in [
        POST_TYPE,
        PAGE_TYPE,
        MEDIA_TYPE,
        ferropress_core::COMMENT_TYPE,
        REDIRECT_TYPE,
        "ImportRecord",
    ] {
        assert_eq!(count(&store, ty).await, 0, "{ty}");
    }
    assert_eq!(count(&store, USER_TYPE).await, users);
}

#[tokio::test]
async fn a_changed_source_updates_and_a_local_edit_is_a_conflict_unless_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;

    // The source changes: the post is updated.
    let changed = wxr::parse(&SAMPLE.replace("Night train north", "Night train further north"))
        .expect("parses");
    let o = apply(&state, &who, &changed, &Options::default()).await;
    assert_eq!(tally(&o, "post").updated, 1, "{}", o.render_tally());
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let title = |o: &ferropress_core::value::Object| o.get("title").cloned();
    let obj = store
        .get(&TypeName::from(POST_TYPE), ObjectId(post))
        .await
        .unwrap();
    assert_eq!(
        title(&obj),
        Some(Value::String("Night train further north".to_owned()))
    );

    // Edited in Ferropress, then the source changes again: a conflict, nothing written.
    let mut fields: FieldMap = HashMap::new();
    fields.insert("title".to_owned(), Value::String("Mine now".to_owned()));
    store
        .update(&TypeName::from(POST_TYPE), ObjectId(post), fields)
        .await
        .unwrap();
    let o = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(tally(&o, "post").conflicts, 1, "{}", o.render_tally());
    assert!(o.report.findings.iter().any(|f| f.code == "edited_locally"));
    let obj = store
        .get(&TypeName::from(POST_TYPE), ObjectId(post))
        .await
        .unwrap();
    assert_eq!(title(&obj), Some(Value::String("Mine now".to_owned())));

    // With overwrite, the export wins.
    let over = Options {
        overwrite: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &sample(), &over).await;
    assert_eq!(tally(&o, "post").updated, 1, "{}", o.render_tally());
    let obj = store
        .get(&TypeName::from(POST_TYPE), ObjectId(post))
        .await
        .unwrap();
    assert_eq!(
        title(&obj),
        Some(Value::String("Night train north".to_owned()))
    );
}

#[tokio::test]
async fn an_author_is_matched_to_an_account_by_email() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    // `ada@example.test`'s account under another username, with ada's export email.
    let mine = fixtures::seed_user(&store, "ada-local", "pw", "editor").await;
    let mut fields: FieldMap = HashMap::new();
    fields.insert(
        "email".to_owned(),
        Value::String("ADA@example.org".to_owned()),
    );
    store
        .update(&TypeName::from(USER_TYPE), mine, fields)
        .await
        .unwrap();
    let o = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(tally(&o, "author").adopted, 1, "{}", o.render_tally());
    assert_eq!(tally(&o, "author").created, 1, "{}", o.render_tally());
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let authors: Vec<ObjectId> = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post),
            field: "author".to_owned(),
        })
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(authors, vec![mine]);
}

#[tokio::test]
async fn a_menu_link_ferropress_refuses_drops_that_item_not_the_menu() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export =
        wxr::parse(&SAMPLE.replace("https://elsewhere.example.net/", "javascript:alert(1)"))
            .expect("parses");
    let o = apply(&state, &who, &export, &Options::default()).await;
    assert_eq!(tally(&o, "menu").created, 1, "{}", o.render_tally());
    assert!(
        o.report
            .findings
            .iter()
            .any(|f| f.code == "menu_item_dropped")
    );
    let menu = by_field(&store, "Menu", "slug", "main")
        .await
        .expect("the menu");
    let detail = crate::admin::menus::service::get_one(&state, &who, menu)
        .await
        .expect("menu");
    assert_eq!(detail.items.len(), 1, "only the page link is left");
}
