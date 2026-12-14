//! Applying a WordPress export end to end over a real store: what each step makes,
//! that a second run writes nothing, a dry run, a changed source, a local edit (a
//! conflict, or replaced with `overwrite`), and authors matched by email.

use super::*;
use crate::admin::AuthedUser;
use crate::admin::media::service as media;
use crate::admin::redirects::service as redirects;
use crate::import::{self, MediaSource, Options, Outcome};
use ferropress_core::TERM_TYPE;
use ferropress_core::actor::Credential;
use ferropress_core::role::Role;
use ferropress_import::wxr::{self, Export};

pub(crate) const SAMPLE: &str =
    include_str!("../../../../ferropress-import/tests/fixtures/sample.wxr");

/// Every file is the same tiny PNG.
pub(super) struct Png;

impl MediaSource for Png {
    async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Ok(super::media::tiny_png())
    }
}

pub(crate) async fn site(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, AuthedUser) {
    site_over(dir, |store| store).await
}

/// [`site`], over `wrap` of its store.
pub(crate) async fn site_over(
    dir: &Path,
    wrap: impl FnOnce(Arc<dyn RhypeStore>) -> Arc<dyn RhypeStore>,
) -> (Arc<dyn RhypeStore>, AppState, AuthedUser) {
    let (store, state) = harness::boot_over(dir, wrap);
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

pub(super) fn sample() -> Export {
    wxr::parse(SAMPLE).expect("the sample parses")
}

pub(super) async fn apply(
    state: &AppState,
    who: &AuthedUser,
    export: &Export,
    opts: &Options,
) -> Outcome {
    let importer = import::Importer::authorize(who).expect("an Administrator");
    import::apply(state, &importer, export, opts, &Png)
        .await
        .expect("the import runs")
}

pub(super) fn tally(o: &Outcome, kind: &str) -> import::Tally {
    o.tally.get(kind).cloned().unwrap_or_default()
}

pub(crate) async fn count(store: &Arc<dyn RhypeStore>, ty: &str) -> usize {
    store.scan(&TypeName::from(ty)).await.expect("scan").len()
}

pub(super) async fn by_field(
    store: &Arc<dyn RhypeStore>,
    ty: &str,
    field: &str,
    value: &str,
) -> Option<u64> {
    store
        .scan(&TypeName::from(ty))
        .await
        .expect("scan")
        .into_iter()
        .find(|o| o.get(field) == Some(&Value::String(value.to_owned())))
        .map(|o| o.id.0)
}

/// Every object of `ty`, each as its id and fields, in id order, to compare runs.
pub(super) async fn snapshot(store: &Arc<dyn RhypeStore>, ty: &str) -> Vec<String> {
    let mut all = store.scan(&TypeName::from(ty)).await.expect("scan");
    all.sort_by_key(|o| o.id.0);
    all.iter()
        .map(|o| {
            let mut fields: Vec<_> = o.fields.iter().map(|(k, v)| format!("{k}={v:?}")).collect();
            fields.sort();
            format!("{}: {}", o.id.0, fields.join(", "))
        })
        .collect()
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
    let records_before = snapshot(&store, "ImportRecord").await;
    let posts_snapshot = snapshot(&store, POST_TYPE).await;
    let second = apply(&state, &who, &export, &Options::default()).await;
    assert!(!second.wrote(), "{}", second.render_tally());
    assert_eq!(count(&store, POST_TYPE).await, posts_before);
    // Not a record rewritten, not a post touched.
    assert_eq!(snapshot(&store, "ImportRecord").await, records_before);
    assert_eq!(snapshot(&store, POST_TYPE).await, posts_snapshot);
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

/// No file can be fetched.
struct Offline;

impl MediaSource for Offline {
    async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Err("offline".to_owned())
    }
}

async fn set(store: &Arc<dyn RhypeStore>, ty: &str, id: u64, field: &str, value: &str) {
    let mut fields: FieldMap = HashMap::new();
    fields.insert(field.to_owned(), Value::String(value.to_owned()));
    store
        .update(&TypeName::from(ty), ObjectId(id), fields)
        .await
        .unwrap();
}

pub(super) async fn field(
    store: &Arc<dyn RhypeStore>,
    ty: &str,
    id: u64,
    name: &str,
) -> Option<Value> {
    store
        .get(&TypeName::from(ty), ObjectId(id))
        .await
        .unwrap()
        .get(name)
        .cloned()
}

#[tokio::test]
async fn a_term_edited_here_stays_an_edit_through_an_unchanged_run() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let travel = by_field(&store, TERM_TYPE, "slug", "travel")
        .await
        .expect("the category");
    set(&store, TERM_TYPE, travel, "description", "Mine").await;

    // An unchanged run keeps it, and must not take the edit in as the import's own.
    let o = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(tally(&o, "term").conflicts, 0, "{}", o.render_tally());

    // The export then changes it: a conflict, and the edit stays.
    let changed = wxr::parse(&SAMPLE.replace("Going places", "Going further")).expect("parses");
    let o = apply(&state, &who, &changed, &Options::default()).await;
    assert_eq!(tally(&o, "term").conflicts, 1, "{}", o.render_tally());
    assert!(o.report.findings.iter().any(|f| f.code == "edited_locally"));
    assert_eq!(
        field(&store, TERM_TYPE, travel, "description").await,
        Some(Value::String("Mine".to_owned()))
    );
}

#[tokio::test]
async fn a_page_keeps_the_template_chosen_here() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let about = by_field(&store, PAGE_TYPE, "slug", "about")
        .await
        .expect("the page");
    set(&store, PAGE_TYPE, about, "template", "page-wide").await;
    let wide = Some(Value::String("page-wide".to_owned()));

    // Choosing a template is an edit: a change in the export is then a conflict.
    let changed = wxr::parse(&SAMPLE.replace("Who we are.", "Who we are now.")).expect("parses");
    let o = apply(&state, &who, &changed, &Options::default()).await;
    assert_eq!(tally(&o, "page").conflicts, 1, "{}", o.render_tally());
    assert_eq!(field(&store, PAGE_TYPE, about, "template").await, wide);

    // Overwritten, the page takes the export's body and keeps its template.
    let over = Options {
        overwrite: true,
        ..Options::default()
    };
    let o = apply(&state, &who, &changed, &over).await;
    assert_eq!(tally(&o, "page").updated, 1, "{}", o.render_tally());
    assert_eq!(field(&store, PAGE_TYPE, about, "template").await, wide);
    let tree = format!("{:?}", field(&store, PAGE_TYPE, about, "block_tree").await);
    assert!(tree.contains("Who we are now."), "{tree}");
}

#[tokio::test]
async fn an_image_that_failed_is_used_once_a_later_run_imports_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = sample();
    let importer = import::Importer::authorize(&who).expect("an Administrator");
    let first = import::apply(&state, &importer, &export, &Options::default(), &Offline)
        .await
        .expect("the import runs");
    assert_eq!(tally(&first, "media").failed, 2, "{}", first.render_tally());
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let featured = || async {
        store
            .get_links(&Edge {
                type_name: TypeName::from(POST_TYPE),
                id: ObjectId(post),
                field: "featured_media".to_owned(),
            })
            .await
            .unwrap()
            .len()
    };
    assert_eq!(featured().await, 0);

    // The source is unchanged, but its image now resolves: the post is written again.
    let second = apply(&state, &who, &export, &Options::default()).await;
    assert_eq!(
        tally(&second, "media").created,
        2,
        "{}",
        second.render_tally()
    );
    assert!(
        tally(&second, "post").updated >= 1,
        "{}",
        second.render_tally()
    );
    assert_eq!(featured().await, 1);

    // And a third run writes nothing.
    let third = apply(&state, &who, &export, &Options::default()).await;
    for kind in ["post", "page", "media", "term"] {
        let t = tally(&third, kind);
        assert_eq!(
            (t.created, t.updated, t.conflicts),
            (0, 0, 0),
            "{kind}: {}",
            third.render_tally()
        );
    }
}

#[tokio::test]
async fn an_image_whose_update_fails_stays_in_the_posts_that_use_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");

    // Alt text the media service refuses: the image's update fails.
    let long = "a".repeat(crate::admin::media::MAX_ALT_BYTES + 1);
    let changed = wxr::parse(&SAMPLE.replace("A cat on a seat", &long)).expect("parses");
    let o = apply(&state, &who, &changed, &Options::default()).await;
    assert_eq!(tally(&o, "media").failed, 1, "{}", o.render_tally());
    // The posts using it keep it (they may take the new alt text in their blocks).
    assert_eq!(tally(&o, "post").conflicts, 0, "{}", o.render_tally());
    let tree = format!("{:?}", field(&store, POST_TYPE, post, "block_tree").await);
    assert!(
        !tree.contains("example.org/wp-content/uploads/2024/03/cat"),
        "{tree}"
    );
    let featured = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post),
            field: "featured_media".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(featured.len(), 1);
}

#[tokio::test]
async fn a_kept_post_is_relinked_when_what_it_links_to_moved_unless_edited() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = sample();
    apply(&state, &who, &export, &Options::default()).await;
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let about = by_field(&store, PAGE_TYPE, "slug", "about")
        .await
        .expect("the page");

    // The page it links to is deleted here, and the post edited: left as it is.
    store
        .delete(&TypeName::from(PAGE_TYPE), ObjectId(about))
        .await
        .unwrap();
    set(&store, POST_TYPE, post, "title", "Mine now").await;
    let o = apply(&state, &who, &export, &Options::default()).await;
    assert_eq!(tally(&o, "post").conflicts, 1, "{}", o.render_tally());
    assert!(o.report.findings.iter().any(|f| f.code == "edited_locally"));
    assert_eq!(
        field(&store, POST_TYPE, post, "title").await,
        Some(Value::String("Mine now".to_owned()))
    );

    // Unedited, the post is written again with that link back to the old site; the
    // run after writes nothing.
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &export, &Options::default()).await;
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let about = by_field(&store, PAGE_TYPE, "slug", "about")
        .await
        .expect("the page");
    store
        .delete(&TypeName::from(PAGE_TYPE), ObjectId(about))
        .await
        .unwrap();
    let o = apply(&state, &who, &export, &Options::default()).await;
    assert_eq!(tally(&o, "post").updated, 1, "{}", o.render_tally());
    let tree = format!("{:?}", field(&store, POST_TYPE, post, "block_tree").await);
    assert!(tree.contains("https://www.example.org/about/"), "{tree}");
    let again = apply(&state, &who, &export, &Options::default()).await;
    let t = tally(&again, "post");
    assert_eq!((t.created, t.updated), (0, 0), "{}", again.render_tally());
}

#[tokio::test]
async fn a_term_whose_update_fails_stays_on_the_posts_that_have_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let trains = by_field(&store, TERM_TYPE, "slug", "trains")
        .await
        .expect("the category");
    // A top-level `trains` made here: moving the export's to the top is refused.
    crate::admin::terms::service::create(
        &state,
        &who,
        &crate::admin::terms::CreateTermRequest {
            taxonomy: "category".to_owned(),
            name: "Trains here".to_owned(),
            slug: Some("trains".to_owned()),
            description: String::new(),
            parent: None,
        },
    )
    .await
    .expect("a top-level trains");
    let before = snapshot(&store, POST_TYPE).await;
    let moved = SAMPLE.replace(
        "<wp:category_parent><![CDATA[travel]]></wp:category_parent>",
        "<wp:category_parent><![CDATA[]]></wp:category_parent>",
    );
    let o = apply(
        &state,
        &who,
        &wxr::parse(&moved).expect("parses"),
        &Options::default(),
    )
    .await;
    assert_eq!(tally(&o, "term").failed, 1, "{}", o.render_tally());
    // The posts in it are not rewritten without it.
    let t = tally(&o, "post");
    assert_eq!((t.updated, t.conflicts), (0, 0), "{}", o.render_tally());
    assert_eq!(snapshot(&store, POST_TYPE).await, before);
    let post = by_field(&store, POST_TYPE, "slug", "night-train-north")
        .await
        .expect("the post");
    let terms: Vec<u64> = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post),
            field: "terms".to_owned(),
        })
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    assert!(terms.contains(&trains), "{terms:?}");
}
