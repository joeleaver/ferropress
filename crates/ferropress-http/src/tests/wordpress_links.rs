//! WordPress ID links end to end on a live site: an export applied through the importer, then
//! `/?p=`, `/?page_id=`, `/?attachment_id=`, `/?cat=` and `/?author=` (and an author's old
//! `/author/<nicename>` address) and the date links (`/?m=`) as a visitor asks for them, with
//! the table kept by the real regen loop.

use std::sync::atomic::Ordering;

use ferropress_core::actor::Credential;
use ferropress_core::import_records::{AUTHOR_ID_KIND, CATEGORY_ID_KIND};
use ferropress_core::media_usage::{HolderKind, MediaRefs, reconcile};
use ferropress_core::role::Role;
use ferropress_core::{IMPORT_RECORD_TYPE, MEDIA_TYPE, PAGE_TYPE, TERM_TYPE};
use ferropress_import::wxr::{self, Export};

use super::health_probes::OutageStore;
use super::live_site::{LiveSite, boot_live_over};
use super::redirect_admin::until_answers;
use super::*;
use crate::admin::AuthedUser;
use crate::admin::tests::import_apply::SAMPLE;
use crate::import::{self, MediaSource, Options, Outcome};

pub(super) const MOVED: StatusCode = StatusCode::MOVED_PERMANENTLY;

/// Every file is a tiny PNG.
struct Png;

impl MediaSource for Png {
    async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Ok(crate::admin::tests::media::tiny_png())
    }
}

/// A live site with the default taxonomies, an administrator, and their session cookie.
pub(super) async fn live(dir: &Path) -> (LiveSite, AuthedUser, String) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    ferropress_core::seed::provision_defaults(store.as_ref())
        .await
        .expect("provision the default taxonomies");
    let site = boot_live_over(dir, store).await;
    let cookie = site.admin_session("root").await;
    let who = AuthedUser {
        id: ObjectId(id_of(&site, USER_TYPE, "slug", "root").await),
        role: Role::Administrator,
        username: "root".to_owned(),
        display_name: "Root".to_owned(),
        credential: Credential::Cli,
    };
    (site, who, cookie)
}

pub(super) async fn save_settings(site: &LiveSite, cookie: &str, values: serde_json::Value) {
    let body = serde_json::json!({ "values": values });
    let (code, body) = site.admin("PUT", "/admin/api/settings", cookie, body).await;
    assert_eq!(code, StatusCode::OK, "settings: {body}");
}

pub(super) async fn apply(site: &LiveSite, who: &AuthedUser, export: &Export) -> Outcome {
    let importer = import::Importer::authorize(who).expect("an Administrator");
    import::apply(&site.state, &importer, export, &Options::default(), &Png)
        .await
        .expect("the import runs")
}

pub(super) fn sample() -> Export {
    wxr::parse(SAMPLE).expect("the sample parses")
}

pub(super) async fn id_of(site: &LiveSite, ty: &str, field: &str, value: &str) -> u64 {
    let rows = site.store.scan(&TypeName::from(ty)).await.expect("scan");
    rows.iter()
        .find(|o| o.get(field) == Some(&Value::String(value.to_owned())))
        .unwrap_or_else(|| panic!("a {ty} whose {field} is {value}"))
        .id
        .0
}

pub(super) async fn set(site: &LiveSite, ty: &str, id: u64, field: &str, value: Value) {
    let patch = HashMap::from([(field.to_owned(), value)]);
    site.store
        .update(&TypeName::from(ty), ObjectId(id), patch)
        .await
        .expect("update");
}

/// What the import made of `kind` `wp_id`: its `(type, id)`.
pub(super) async fn made(site: &LiveSite, source: &str, kind: &str, wp_id: &str) -> (String, u64) {
    let records = ferropress_core::import_records::load_source(site.store.as_ref(), source)
        .await
        .expect("records");
    let key = ferropress_core::import_records::record_key(source, kind, wp_id);
    let r = records.get(&key).unwrap_or_else(|| panic!("{key}"));
    (r.target_type.clone(), r.target_id)
}

pub(super) async fn text(site: &LiveSite, ty: &str, id: u64, field: &str) -> String {
    let obj = site
        .store
        .get(&TypeName::from(ty), ObjectId(id))
        .await
        .expect("get");
    match obj.get(field) {
        Some(Value::String(s)) => s.clone(),
        other => panic!("{ty} {id}'s {field} is {other:?}"),
    }
}

/// The `Cache-Control` a GET of `path` answers with.
async fn cache_control(site: &LiveSite, path: &str) -> Option<String> {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = router(site.state.clone()).oneshot(request).await.unwrap();
    response
        .headers()
        .get(header::CACHE_CONTROL)
        .map(|v| v.to_str().unwrap().to_owned())
}

#[tokio::test]
async fn each_id_link_goes_to_the_items_current_url() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, cookie) = live(tmp.path()).await;
    let (status, _, front) = site.visit("/?p=10").await;
    assert_eq!(status, StatusCode::OK, "nothing imported: the front page");
    assert_eq!(front, site.visit("/").await.2);

    let source = apply(&site, &who, &sample()).await.source;
    let (_, post) = made(&site, &source, "post", "10").await;
    let (_, page) = made(&site, &source, "page", "11").await;
    let (_, image) = made(&site, &source, "media", "20").await;
    let post_url = format!("/{}", text(&site, POST_TYPE, post, "slug").await);
    let page_url = format!("/{}", text(&site, PAGE_TYPE, page, "path").await);
    let image_url = ferropress_core::media_url(&text(&site, MEDIA_TYPE, image, "uuid").await);
    for (link, to) in [
        ("/?p=10", post_url.as_str()),
        ("/?page_id=11", &page_url),
        ("/?attachment_id=20", &image_url),
        ("/?cat=3", "/category/travel"),
        ("/?cat=4", "/category/travel/trains"),
        // WordPress finds any of the three through any of their parameters.
        ("/?p=11", &page_url),
        ("/?p=20", &image_url),
        ("/?page_id=10", &post_url),
    ] {
        until_answers(&site, link, (MOVED, Some(to))).await;
        assert_eq!(
            cache_control(&site, link).await.as_deref(),
            Some("no-store")
        );
    }
    until_answers(
        &site,
        "/?utm_source=a%20b&p=10&post_type=post&utm_medium=x",
        (
            MOVED,
            Some(&format!("{post_url}?utm_source=a%20b&utm_medium=x")),
        ),
    )
    .await;

    // A later change of URL is followed: a post's slug, a category's.
    set(
        &site,
        POST_TYPE,
        post,
        "slug",
        Value::String("renamed".into()),
    )
    .await;
    until_answers(&site, "/?p=10", (MOVED, Some("/renamed"))).await;
    let travel = id_of(&site, TERM_TYPE, "slug", "travel").await;
    set(
        &site,
        TERM_TYPE,
        travel,
        "slug",
        Value::String("trips".into()),
    )
    .await;
    until_answers(&site, "/?cat=4", (MOVED, Some("/category/trips/trains"))).await;

    // The page a site shows at its root is canonical there.
    save_settings(
        &site,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "page", "reading.page_on_front": page }),
    )
    .await;
    until_answers(
        &site,
        "/?page_id=11&utm_source=x",
        (MOVED, Some("/?utm_source=x")),
    )
    .await;
}

#[tokio::test]
async fn an_id_that_leads_nowhere_public_is_one_and_the_same_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, _) = live(tmp.path()).await;
    let source = apply(&site, &who, &sample()).await.source;
    let (_, post) = made(&site, &source, "post", "10").await;
    let (_, image) = made(&site, &source, "media", "20").await;
    let (_, page) = made(&site, &source, "page", "11").await;
    for link in ["/?p=10", "/?page_id=11", "/?attachment_id=20", "/?cat=4"] {
        site.visit_until(link, "its redirect", |s, _| s == MOVED)
            .await;
    }

    let unknown = site.visit("/?p=99999").await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    assert_eq!(
        cache_control(&site, "/?p=99999").await.as_deref(),
        Some("no-store")
    );

    // Unpublished, scheduled, deleted since.
    set(
        &site,
        POST_TYPE,
        post,
        "status",
        Value::String("scheduled".into()),
    )
    .await;
    // The post shows the image, which keeps it from being deleted.
    let featured = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: ObjectId(post),
        field: "featured_media".to_owned(),
    };
    site.store
        .unlink(&featured, ObjectId(image))
        .await
        .expect("unlink the image");
    let usage = TypeName::from(ferropress_core::MEDIA_USAGE_TYPE);
    for row in site.store.scan(&usage).await.expect("scan") {
        site.store.delete(&usage, row.id).await.expect("delete");
    }
    site.store
        .delete(&TypeName::from(MEDIA_TYPE), ObjectId(image))
        .await
        .expect("delete the image");
    site.store
        .delete(&TypeName::from(PAGE_TYPE), ObjectId(page))
        .await
        .expect("delete the page");
    let trains = id_of(&site, TERM_TYPE, "slug", "trains").await;
    site.store
        .delete(&TypeName::from(TERM_TYPE), ObjectId(trains))
        .await
        .expect("delete the category");
    let huge = format!("/?p={}", "9".repeat(40));
    for link in [
        "/?p=10",
        "/?page_id=11",
        "/?attachment_id=20",
        "/?cat=4",
        // Imported as a draft and as trash; never imported.
        "/?p=50",
        "/?p=52",
        "/?cat=77",
        huge.as_str(),
    ] {
        site.visit_until(link, "not found", |s, _| s == StatusCode::NOT_FOUND)
            .await;
        assert_eq!(site.visit(link).await, unknown, "{link}");
    }

    // What names no ID is the front page, as it always was.
    let front = site.visit("/").await;
    assert_eq!(front.0, StatusCode::OK);
    assert_eq!(cache_control(&site, "/").await, None);
    for link in ["/?p=abc", "/?p=", "/?p=0", "/?cat=3,4", "/?utm_source=x"] {
        assert_eq!(site.visit(link).await, front, "{link}");
        assert_eq!(cache_control(&site, link).await, None, "{link}");
    }
}

#[tokio::test]
async fn an_imported_authors_id_and_old_address_go_to_their_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, _) = live(tmp.path()).await;
    let source = apply(&site, &who, &sample()).await.source;
    let (ty, ada) = made(&site, &source, AUTHOR_ID_KIND, "1").await;
    assert_eq!(ty, USER_TYPE);
    assert_eq!(
        made(&site, &source, "author", "ada").await,
        (USER_TYPE.to_owned(), ada)
    );
    // The address is made from the display name, never the login.
    assert_eq!(
        text(&site, USER_TYPE, ada, "author_slug").await,
        "ada-example"
    );

    for (link, to) in [
        ("/?author=1", "/author/ada-example"),
        ("/?author=2&utm_source=x", "/author/bo-sample?utm_source=x"),
        ("/author/ada/", "/author/ada-example"),
        ("/author/ada/page/2", "/author/ada-example/page/2"),
        ("/author/bo/feed", "/author/bo-sample/feed"),
        (
            "/author/bo/feed/atom/?x=1",
            "/author/bo-sample/feed/atom?x=1",
        ),
    ] {
        until_answers(&site, link, (MOVED, Some(to))).await;
    }
    let (status, _, _) = site.visit("/author/ada-example").await;
    assert_eq!(status, StatusCode::OK, "the archive itself");
    for missing in [
        "/author/ada/page/1",
        "/author/ada/other",
        "/author/ada/feed/rss",
        "/author/carol",
        "/?author=9",
    ] {
        let (status, _, _) = site.visit(missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }

    // An author left with no published post has no archive, so nothing to send them to.
    let (_, packing) = made(&site, &source, "post", "12").await;
    set(
        &site,
        POST_TYPE,
        packing,
        "status",
        Value::String("draft".into()),
    )
    .await;
    for link in ["/?author=2", "/author/bo", "/author/bo-sample"] {
        site.visit_until(link, "not found", |s, _| s == StatusCode::NOT_FOUND)
            .await;
    }
}

#[tokio::test]
async fn a_date_link_goes_to_its_archive_while_there_is_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, cookie) = live(tmp.path()).await;
    let front = site.visit("/").await;
    assert_eq!(site.visit("/?m=202403").await, front, "nothing imported");

    // The sample has posts on 2024-03-05 and 2023-11-20.
    let source = apply(&site, &who, &sample()).await.source;
    let (_, post) = made(&site, &source, "post", "10").await;
    let (_, packing) = made(&site, &source, "post", "12").await;
    let post_url = format!("/{}", text(&site, POST_TYPE, post, "slug").await);
    let unknown = site.visit("/?p=99999").await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    for (link, to) in [
        ("/?m=2024", "/2024"),
        ("/?m=202403", "/2024/03"),
        ("/?m=20240305&utm_source=x", "/2024/03/05?utm_source=x"),
        // An item beats the date, and the date a category or an author.
        ("/?m=202403&p=10", post_url.as_str()),
        ("/?cat=3&author=1&m=202403", "/2024/03"),
    ] {
        until_answers(&site, link, (MOVED, Some(to))).await;
        let stored = cache_control(&site, link).await;
        assert_eq!(stored.as_deref(), Some("no-store"), "{link}");
    }
    let (status, _, _) = site.visit("/2024/03/05").await;
    assert_eq!(status, StatusCode::OK, "the archive itself");

    // No posts then, no such date, no kind of date.
    for link in [
        "/?m=2019",
        "/?m=202407",
        "/?m=20240306",
        "/?m=202413",
        "/?m=20240230",
        "/?m=0000",
        "/?m=20240",
        "/?m=2024030511",
    ] {
        assert_eq!(site.visit(link).await, unknown, "{link}");
        let stored = cache_control(&site, link).await;
        assert_eq!(stored.as_deref(), Some("no-store"), "{link}");
    }
    // What names no date is the front page; a search stays one.
    let front = site.visit("/").await;
    for link in ["/?m=", "/?m=0", "/?m=abc"] {
        assert_eq!(site.visit(link).await, front, "{link}");
    }
    assert_eq!(site.visit("/?s=x&m=202403").await.0, StatusCode::OK);

    // A post at the period's own path takes the archive's place, so the link has nowhere to go.
    set(
        &site,
        POST_TYPE,
        packing,
        "slug",
        Value::String("2023".into()),
    )
    .await;
    site.visit_until("/?m=2023", "not found", |s, _| s == StatusCode::NOT_FOUND)
        .await;
    until_answers(&site, "/?m=202311", (MOVED, Some("/2023/11"))).await;

    save_settings(
        &site,
        &cookie,
        serde_json::json!({ "reading.date_archives": false }),
    )
    .await;
    site.visit_until("/?m=202403", "not found", |s, _| s == StatusCode::NOT_FOUND)
        .await;
}

/// IDs can be counted through, so an image's answers only while something published uses it.
#[tokio::test]
async fn an_image_only_unpublished_content_uses_is_not_given_away() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, _) = live(tmp.path()).await;
    let source = apply(&site, &who, &sample()).await.source;
    let (_, image) = made(&site, &source, "media", "20").await;
    let image_url = ferropress_core::media_url(&text(&site, MEDIA_TYPE, image, "uuid").await);
    let shown = (MOVED, Some(image_url.as_str()));
    until_answers(&site, "/?attachment_id=20", shown).await;
    let unknown = site.visit("/?p=99999").await;

    // A store that can't say is an error, not a dead link.
    let down = OutageStore::new();
    down.down.store(true, Ordering::SeqCst);
    let mut state = site.state.clone();
    state.store = Arc::new(down);
    let (code, _) = get(&state, "/?attachment_id=20").await;
    assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR);

    // Everything that uses it, by each way there is.
    let links = async |field: &str| {
        let edge = Edge {
            type_name: TypeName::from(MEDIA_TYPE),
            id: ObjectId(image),
            field: field.to_owned(),
        };
        let rows = site.store.get_links(&edge).await.expect("links");
        rows.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    let usage = TypeName::from(ferropress_core::MEDIA_USAGE_TYPE);
    let sets = links("used_in").await;
    let mut users = Vec::new();
    for (ty, featured, holder) in [
        (POST_TYPE, "featured_by_posts", "post"),
        (PAGE_TYPE, "featured_by_pages", "page"),
    ] {
        let featuring = links(featured).await;
        let holding = site.store.get_links_many(&usage, &sets, holder).await;
        let holding = holding.expect("holders").into_iter().flatten();
        users.extend(featuring.into_iter().chain(holding).map(|id| (ty, id.0)));
    }
    users.sort_unstable();
    users.dedup();
    assert!(!users.is_empty());

    let status = |s: &str| Value::String(s.into());
    for hidden in ["private", "draft", "scheduled", "trash"] {
        for &(ty, id) in &users {
            set(&site, ty, id, "status", status(hidden)).await;
        }
        for link in ["/?attachment_id=20", "/?p=20", "/?page_id=20"] {
            site.visit_until(link, "not found", |s, _| s == StatusCode::NOT_FOUND)
                .await;
            assert_eq!(site.visit(link).await, unknown, "{hidden}: {link}");
        }
        // Any one of them published is enough.
        for &(ty, id) in &users {
            set(&site, ty, id, "status", status("published")).await;
            until_answers(&site, "/?attachment_id=20", shown).await;
            set(&site, ty, id, "status", status(hidden)).await;
            site.visit_until("/?attachment_id=20", "not found", |s, _| {
                s == StatusCode::NOT_FOUND
            })
            .await;
        }
    }

    // Each way of using it counts alone: in a post's or a page's body, or as its featured
    // image.
    let (_, post) = made(&site, &source, "post", "10").await;
    let (_, page) = made(&site, &source, "page", "11").await;
    for (ty, id) in [(POST_TYPE, post), (PAGE_TYPE, page)] {
        set(&site, ty, id, "status", status("published")).await;
    }
    until_answers(&site, "/?attachment_id=20", shown).await;
    let featured = |ty: &str, id: u64| Edge {
        type_name: TypeName::from(ty),
        id: ObjectId(id),
        field: "featured_media".to_owned(),
    };
    let image = ObjectId(image);
    let by_post = featured(POST_TYPE, post);
    site.store.unlink(&by_post, image).await.expect("unlink");
    assert_eq!(site.visit("/?attachment_id=20").await.0, MOVED);
    let posts = TypeName::from(POST_TYPE);
    let row = site.store.get(&posts, ObjectId(post)).await.expect("post");
    let tree = row.get("block_tree").cloned();
    for set in sets {
        site.store.delete(&usage, set).await.expect("delete");
    }
    assert_eq!(site.visit("/?attachment_id=20").await, unknown);
    set(&site, PAGE_TYPE, page, "block_tree", tree.expect("a body")).await;
    let store = site.store.as_ref();
    reconcile(
        store,
        HolderKind::Page,
        ObjectId(page),
        MediaRefs::of_content,
    )
    .await
    .expect("index the page's images");
    assert_eq!(site.visit("/?attachment_id=20").await.0, MOVED);
    for set in store.scan(&usage).await.expect("scan") {
        store.delete(&usage, set.id).await.expect("delete");
    }
    assert_eq!(site.visit("/?attachment_id=20").await, unknown);
    for (ty, id) in [(POST_TYPE, post), (PAGE_TYPE, page)] {
        let edge = featured(ty, id);
        let none = Default::default();
        site.store.link(&edge, image, none).await.expect("link");
        assert_eq!(site.visit("/?attachment_id=20").await.0, MOVED, "{ty}");
        site.store.unlink(&edge, image).await.expect("unlink");
        assert_eq!(site.visit("/?attachment_id=20").await, unknown, "{ty}");
    }
}

/// A site imported before category IDs were recorded: what its records hold is enough for
/// everything else on the first boot, and one more run of the import brings the categories.
#[tokio::test]
async fn a_site_imported_before_works_and_a_re_run_adds_its_categories() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, who, _) = live(tmp.path()).await;
    apply(&first, &who, &sample()).await;
    let ty = TypeName::from(IMPORT_RECORD_TYPE);
    let is_category_id = |o: &ferropress_core::value::Object| {
        o.get("kind") == Some(&Value::String(CATEGORY_ID_KIND.into()))
    };
    let before = first.store.scan(&ty).await.unwrap();
    let mut dropped = 0;
    for row in before.iter().filter(|o| is_category_id(o)) {
        first.store.delete(&ty, row.id).await.unwrap();
        dropped += 1;
    }
    assert_eq!(dropped, 2, "travel and trains");
    // The table drops them too, live.
    first
        .visit_until("/?cat=3", "not found", |s, _| s == StatusCode::NOT_FOUND)
        .await;

    let store = Arc::clone(&first.store);
    drop(first);
    let site = boot_live_over(&tmp.path().join("again"), store).await;
    for link in ["/?p=10", "/?page_id=11", "/?attachment_id=20"] {
        assert_eq!(site.visit(link).await.0, MOVED, "{link}");
    }
    assert_eq!(site.visit("/?cat=3").await.0, StatusCode::NOT_FOUND);

    let again = apply(&site, &who, &sample()).await;
    assert!(
        again.tally.values().all(|t| !t.wrote()),
        "{}",
        again.render_tally()
    );
    until_answers(&site, "/?cat=3", (MOVED, Some("/category/travel"))).await;
    let after = site.store.scan(&ty).await.unwrap();
    assert_eq!(after.len(), before.len(), "only the category IDs came back");
}

/// Two old sites hold a post 10. This site's own wins, then the one imported first; one whose
/// item is not public leaves the link to the other.
#[tokio::test]
async fn two_sources_with_one_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, cookie) = live(tmp.path()).await;
    let first = apply(&site, &who, &sample()).await.source;
    let mut other = sample();
    for url in [
        &mut other.base_blog_url,
        &mut other.base_site_url,
        &mut other.link,
    ] {
        *url = "https://other.example".to_owned();
    }
    for item in &mut other.items {
        item.slug = format!("{}-other", item.slug);
    }
    let second = apply(&site, &who, &other).await.source;
    assert_eq!(second, "wp:other.example");
    let (_, a) = made(&site, &first, "post", "10").await;
    let (_, b) = made(&site, &second, "post", "10").await;
    let url = async |id| format!("/{}", text(&site, POST_TYPE, id, "slug").await);
    let (a_url, b_url) = (url(a).await, url(b).await);
    assert_ne!(a_url, b_url);

    until_answers(&site, "/?p=10", (MOVED, Some(&a_url))).await;
    save_settings(
        &site,
        &cookie,
        serde_json::json!({ "site.url": "https://other.example" }),
    )
    .await;
    until_answers(&site, "/?p=10", (MOVED, Some(&b_url))).await;
    set(&site, POST_TYPE, b, "status", Value::String("draft".into())).await;
    until_answers(&site, "/?p=10", (MOVED, Some(&a_url))).await;
}

/// An attachment that is a document is a site file here: its ID links go to the file.
#[tokio::test]
async fn an_attachment_id_link_goes_to_the_site_file_it_became() {
    struct Pdf;
    impl MediaSource for Pdf {
        async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
            Ok(b"%PDF-1.4".to_vec())
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, cookie) = live(tmp.path()).await;
    // The sample's dog, had it been a PDF.
    let export = wxr::parse(&SAMPLE.replace("2024/03/dog.png", "2024/03/dog.pdf")).unwrap();
    let importer = import::Importer::authorize(&who).expect("an Administrator");
    import::apply(&site.state, &importer, &export, &Options::default(), &Pdf)
        .await
        .expect("the import runs");
    let path = "/wp-content/uploads/2024/03/dog.pdf";
    until_answers(&site, "/?attachment_id=21", (MOVED, Some(path))).await;
    site.visit_until(path, "the file", |s, _| s == StatusCode::OK)
        .await;
    let id = id_of(&site, "SiteFile", "path", path).await;
    let uri = format!("/admin/api/site-files/{id}");
    let (status, body) = site
        .admin("DELETE", &uri, &cookie, serde_json::json!({}))
        .await;
    assert!(status.is_success(), "{body}");
    site.visit_until("/?attachment_id=21", "nothing", |s, _| {
        s == StatusCode::NOT_FOUND
    })
    .await;
}
