//! Media aliases end to end on a live site: old upload paths written over MCP and the admin
//! API answer `301` to the media item's current URL, through the real feed follower that
//! keeps the alias table current beside the regen loop; what holds a path before an alias wins, at
//! write time and at serve time; and a few thousand aliases are kept and answered without
//! the alias table ever being scanned after boot.

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use serde_json::json;

use ferropress_core::MEDIA_ALIAS_TYPE;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{
    Compare, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery,
};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object};

use super::date_archives::{MAR_15, seed_dated};
use super::live_site::{boot_live, boot_live_over};
use super::redirect_admin::until_answers;
use super::*;
use crate::mcp::tests::{call, ok, refused, token_for, token_of};

/// A valid 1×1 PNG, base64.
const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";

#[tokio::test]
async fn old_paths_written_over_mcp_redirect_to_the_media_url() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;

    let up = ok(
        &site.state,
        &token,
        "upload_media",
        json!({
            "filename": "photo.png",
            "data_base64": TINY_PNG,
            "aliases": [
                "/wp-content/uploads/2016/06/photo.png",
                "/wp-content/uploads/2016/06/photo-300x200.png/",
                "/wp-content/uploads/2016/06/my%20photo.png",
            ],
        }),
    )
    .await;
    let id = up["id"].as_u64().unwrap();
    let url = up["url"].as_str().unwrap().to_owned();
    // Answered in the stored form: normalized, sorted.
    assert_eq!(
        up["aliases"],
        json!([
            "/wp-content/uploads/2016/06/my%20photo.png",
            "/wp-content/uploads/2016/06/photo-300x200.png",
            "/wp-content/uploads/2016/06/photo.png",
        ])
    );
    let got = ok(&site.state, &token, "get_media", json!({ "id": id })).await;
    assert_eq!(got["aliases"], up["aliases"]);

    let moved = (StatusCode::MOVED_PERMANENTLY, Some(url.as_str()));
    until_answers(&site, "/wp-content/uploads/2016/06/photo.png", moved).await;
    until_answers(
        &site,
        "/wp-content/uploads/2016/06/photo-300x200.png",
        moved,
    )
    .await;
    until_answers(&site, "/wp-content/uploads/2016/06/my%20photo.png", moved).await;
    let (status, _, bytes) = super::media_serving::fetch(&site.state, &url).await;
    assert_eq!(status, StatusCode::OK, "the redirect lands on the image");
    assert!(bytes.starts_with(b"\x89PNG"), "and serves its bytes");

    // Replacing the set drops the old paths and serves the new one.
    let after = ok(
        &site.state,
        &token,
        "set_media_aliases",
        json!({ "id": id, "aliases": ["/wp-content/uploads/2016/06/photo.png", "/old/dot.png"] }),
    )
    .await;
    assert_eq!(
        after["aliases"],
        json!(["/old/dot.png", "/wp-content/uploads/2016/06/photo.png"])
    );
    until_answers(&site, "/old/dot.png", moved).await;
    until_answers(
        &site,
        "/wp-content/uploads/2016/06/photo-300x200.png",
        (StatusCode::NOT_FOUND, None),
    )
    .await;

    // Deleting the item takes its old paths with it.
    ok(&site.state, &token, "delete_media", json!({ "id": id })).await;
    until_answers(&site, "/old/dot.png", (StatusCode::NOT_FOUND, None)).await;
    until_answers(
        &site,
        "/wp-content/uploads/2016/06/photo.png",
        (StatusCode::NOT_FOUND, None),
    )
    .await;
}

#[tokio::test]
async fn the_admin_api_sets_and_lists_old_paths() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    let cookie = site.admin_session("owner").await;
    let up = ok(
        &site.state,
        &token,
        "upload_media",
        json!({ "filename": "a.png", "data_base64": TINY_PNG }),
    )
    .await;
    assert_eq!(up["aliases"], json!([]));
    let id = up["id"].as_u64().unwrap();
    let url = up["url"].as_str().unwrap().to_owned();

    let (status, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/media/{id}/aliases"),
            &cookie,
            json!({ "aliases": ["/uploads/caf%C3%A9.png"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["aliases"], json!(["/uploads/café.png"]));
    let (status, body) = site
        .admin(
            "GET",
            &format!("/admin/api/media/{id}"),
            &cookie,
            json!(null),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["aliases"], json!(["/uploads/café.png"]));
    until_answers(
        &site,
        "/uploads/caf%C3%A9.png",
        (StatusCode::MOVED_PERMANENTLY, Some(url.as_str())),
    )
    .await;

    // A bad path is a 400 naming the field and the path; nothing changes.
    let (status, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/media/{id}/aliases"),
            &cookie,
            json!({ "aliases": ["/fine.png", "/x.png?ver=2"] }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "aliases");
    assert!(
        body["error"].as_str().unwrap().contains("/x.png?ver=2"),
        "{body}"
    );
    let (_, body) = site
        .admin(
            "GET",
            &format!("/admin/api/media/{id}"),
            &cookie,
            json!(null),
        )
        .await;
    assert_eq!(body["aliases"], json!(["/uploads/café.png"]));

    // An empty list removes them all.
    let (status, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/media/{id}/aliases"),
            &cookie,
            json!({ "aliases": [] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["aliases"], json!([]));
    until_answers(
        &site,
        "/uploads/caf%C3%A9.png",
        (StatusCode::NOT_FOUND, None),
    )
    .await;
}

/// Old paths are public redirects, so they need `ManageRedirects` (Administrator), not just
/// the right to upload and manage the item: an Author may upload, but not with old paths, and
/// may not set them on their own item, over MCP or the admin API.
#[tokio::test]
async fn only_an_administrator_may_set_old_paths() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let author = token_for(&site.store, "writer", "author").await;
    let old = "/wp-content/uploads/2016/06/mine.png";

    let kind = refused(
        &site.state,
        &author,
        "upload_media",
        json!({ "filename": "a.png", "data_base64": TINY_PNG, "aliases": [old] }),
    )
    .await;
    assert_eq!(kind, "forbidden");
    let up = ok(
        &site.state,
        &author,
        "upload_media",
        json!({ "filename": "a.png", "data_base64": TINY_PNG }),
    )
    .await;
    let id = up["id"].as_u64().unwrap();
    let listed = ok(&site.state, &author, "list_media", json!({})).await;
    assert_eq!(listed["total"], 1, "the refused upload stored nothing");

    let kind = refused(
        &site.state,
        &author,
        "set_media_aliases",
        json!({ "id": id, "aliases": [old] }),
    )
    .await;
    assert_eq!(kind, "forbidden");

    // Over the admin API, as the same author (who may otherwise manage the item: the alt
    // text save succeeds), the old paths are refused.
    let cookie = site.session_as("writer2", "author").await;
    let writer2 = site
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(USER_TYPE),
            field: "slug".to_owned(),
            op: Compare::Eq,
            value: Value::String("writer2".to_owned()),
            limit: Some(1),
        })
        .await
        .expect("find writer2")[0]
        .id;
    let writer2_token = token_of(&site.store, writer2).await;
    let theirs = ok(
        &site.state,
        &writer2_token,
        "upload_media",
        json!({ "filename": "b.png", "data_base64": TINY_PNG }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let (status, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/media/{theirs}"),
            &cookie,
            json!({ "alt": "mine" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/media/{theirs}/aliases"),
            &cookie,
            json!({ "aliases": [old] }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let got = ok(&site.state, &author, "get_media", json!({ "id": id })).await;
    assert_eq!(got["aliases"], json!([]));
    let (status, _, _) = site.visit(old).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_old_path_is_refused_where_something_else_answers_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    let upload = |name: &'static str| {
        let state = site.state.clone();
        let token = token.clone();
        async move {
            ok(
                &state,
                &token,
                "upload_media",
                json!({ "filename": name, "data_base64": TINY_PNG }),
            )
            .await["id"]
                .as_u64()
                .unwrap()
        }
    };
    let a = upload("a.png").await;
    let b = upload("b.png").await;
    ok(
        &site.state,
        &token,
        "set_media_aliases",
        json!({ "id": a, "aliases": ["/old/a.png"] }),
    )
    .await;
    ok(
        &site.state,
        &token,
        "create_redirect",
        json!({ "from_path": "/old/redirected.png", "to_path": "/elsewhere" }),
    )
    .await;
    ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Hello", "slug": "hello", "status": "draft", "markdown": "Hi." }),
    )
    .await;

    let refusal = |aliases: serde_json::Value| {
        let state = site.state.clone();
        let token = token.clone();
        async move {
            let (is_error, answer) = call(
                &state,
                &token,
                "set_media_aliases",
                json!({ "id": b, "aliases": aliases }),
            )
            .await;
            assert!(is_error, "should be refused: {answer}");
            assert_eq!(answer["field"], "aliases", "{answer}");
            (
                answer["error"].as_str().unwrap().to_owned(),
                answer["message"].as_str().unwrap().to_owned(),
            )
        }
    };
    // Another item has it: the item is named.
    let (kind, message) = refusal(json!(["/old/b.png", "/old/a.png"])).await;
    assert_eq!(kind, "conflict");
    assert!(message.contains(&format!("media {a}")), "{message}");
    // A redirect, a post (even a draft) and the front page are served before an alias.
    for path in ["/old/redirected.png", "/hello", "/page/2"] {
        assert_eq!(refusal(json!([path])).await.0, "conflict", "{path}");
    }
    // The site's own routes are never an alias.
    for path in [
        "/media/abc",
        "/feed.xml",
        "/admin/x",
        "/api/search",
        "/_fp/x",
    ] {
        assert_eq!(refusal(json!([path])).await.0, "invalid_input", "{path}");
    }
    // Nothing was written for `b`.
    let got = ok(&site.state, &token, "get_media", json!({ "id": b })).await;
    assert_eq!(got["aliases"], json!([]));
    // An upload with a bad alias stores nothing.
    assert_eq!(
        refused(
            &site.state,
            &token,
            "upload_media",
            json!({ "filename": "c.png", "data_base64": TINY_PNG, "aliases": ["/old/a.png"] }),
        )
        .await,
        "conflict"
    );
    let page = ok(&site.state, &token, "list_media", json!({})).await;
    assert_eq!(page["total"], 2, "the refused upload left no item behind");
}

/// A date archive and the feeds the page fallback claims are served before an alias, so an
/// old path there is refused; a file path under a period's path is not an archive and is
/// accepted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_path_is_refused_where_a_date_archive_or_a_claimed_feed_answers() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    seed_dated(&store, "ides", "Ides", MAR_15, &[]).await;
    let site = boot_live_over(tmp.path(), store).await;
    let token = token_for(&site.store, "root", "administrator").await;
    let up = ok(
        &site.state,
        &token,
        "upload_media",
        json!({ "filename": "a.png", "data_base64": TINY_PNG }),
    )
    .await;
    let id = up["id"].clone();
    for path in [
        "/2024",
        "/2024/03",
        "/2024/03/15",
        "/2024/page/1",
        "/comments/feed",
        "/comments/feed/atom",
    ] {
        let (is_error, answer) = call(
            &site.state,
            &token,
            "set_media_aliases",
            json!({ "id": id, "aliases": [path] }),
        )
        .await;
        assert!(is_error, "{path} should be refused: {answer}");
        assert_eq!(answer["error"], "conflict", "{path}: {answer}");
    }
    // Periods with no posts are no archive, and a file under a period's path is not one.
    let set = ok(
        &site.state,
        &token,
        "set_media_aliases",
        json!({ "id": id, "aliases": ["/2023/01", "/2024/03/photo.jpg"] }),
    )
    .await;
    assert_eq!(set["aliases"], json!(["/2023/01", "/2024/03/photo.jpg"]));
    let url = up["url"].as_str().unwrap();
    until_answers(
        &site,
        "/2024/03/photo.jpg",
        (StatusCode::MOVED_PERMANENTLY, Some(url)),
    )
    .await;
    // The archive itself still answers.
    until_answers(&site, "/2024/03", (StatusCode::OK, None)).await;
}

/// Something written at an aliased path AFTER the alias wins at serve time: a redirect row,
/// then a post. Removing them hands the path back to the alias.
#[tokio::test]
async fn a_redirect_or_content_at_an_aliased_path_is_served_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    let up = ok(
        &site.state,
        &token,
        "upload_media",
        json!({ "filename": "a.png", "data_base64": TINY_PNG, "aliases": ["/legacy", "/hello"] }),
    )
    .await;
    let url = up["url"].as_str().unwrap().to_owned();
    let to_media = (StatusCode::MOVED_PERMANENTLY, Some(url.as_str()));
    until_answers(&site, "/legacy", to_media).await;
    until_answers(&site, "/hello", to_media).await;

    let redirect = ok(
        &site.state,
        &token,
        "create_redirect",
        json!({ "from_path": "/legacy", "to_path": "/new", "status_code": 302 }),
    )
    .await;
    until_answers(&site, "/legacy", (StatusCode::FOUND, Some("/new"))).await;
    ok(
        &site.state,
        &token,
        "delete_redirect",
        json!({ "id": redirect["id"] }),
    )
    .await;
    until_answers(&site, "/legacy", to_media).await;

    ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Hello", "slug": "hello", "status": "published", "markdown": "Hi." }),
    )
    .await;
    until_answers(&site, "/hello", (StatusCode::OK, None)).await;
    // The alias is kept (dormant) and saving the set again doesn't drop it.
    let again = ok(
        &site.state,
        &token,
        "set_media_aliases",
        json!({ "id": up["id"], "aliases": ["/legacy", "/hello"] }),
    )
    .await;
    assert_eq!(again["aliases"], json!(["/hello", "/legacy"]));
}

/// A store that counts scans of the alias table, so a test can prove nothing scans it.
struct ScanCounting {
    inner: Arc<dyn RhypeStore>,
    alias_scans: AtomicUsize,
}

#[async_trait]
impl RhypeStore for ScanCounting {
    async fn create(&self, t: &TypeName, f: FieldMap) -> CoreResult<ObjectId> {
        self.inner.create(t, f).await
    }
    async fn create_batch(&self, t: &TypeName, r: Vec<FieldMap>) -> CoreResult<Vec<ObjectId>> {
        self.inner.create_batch(t, r).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.inner.transaction(txn).await
    }
    async fn get(&self, t: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.inner.get(t, id).await
    }
    async fn get_many(&self, t: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.inner.get_many(t, ids).await
    }
    async fn scan(&self, t: &TypeName) -> CoreResult<Vec<Object>> {
        if t.as_str() == MEDIA_ALIAS_TYPE {
            self.alias_scans.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.scan(t).await
    }
    async fn update(&self, t: &TypeName, id: ObjectId, p: FieldMap) -> CoreResult<()> {
        self.inner.update(t, id, p).await
    }
    async fn delete(&self, t: &TypeName, id: ObjectId) -> CoreResult<()> {
        self.inner.delete(t, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, f: FieldMap) -> CoreResult<()> {
        self.inner.link(from, to, f).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        t: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.inner.get_links_many(t, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, q: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.inner.vector_search(q).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(&self, f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(f).await
    }
}

/// A migrated site's scale: 300 items with 10 old paths each (3,000 aliases), written a
/// set at a time as an importer would. Every path answers, an item's set is read back, and
/// after the one scan at boot nothing scans the alias table: not a write, not the live
/// table's upkeep, not a lookup, not a read of an item's aliases.
#[tokio::test]
async fn thousands_of_aliases_are_served_without_scanning() {
    const ITEMS: usize = 300;
    const VARIANTS: [&str; 10] = [
        "",
        "-150x150",
        "-300x200",
        "-768x512",
        "-1024x683",
        "-1536x1024",
        "-2048x1365",
        "-scaled",
        "-e1466000000000",
        "-rotated",
    ];
    let tmp = tempfile::tempdir().expect("tempdir");
    let counting = Arc::new(ScanCounting {
        inner: Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store")),
        alias_scans: AtomicUsize::new(0),
    });
    let site = boot_live_over(tmp.path(), counting.clone()).await;
    let booted_scans = counting.alias_scans.load(Ordering::SeqCst);
    let token = token_for(&site.store, "root", "administrator").await;

    let mut items = Vec::with_capacity(ITEMS);
    for n in 0..ITEMS {
        // Seed the item rows straight into the store (the upload path is covered above);
        // each set is written through the API, as an importer writes them.
        let mut f = FieldMap::new();
        let uuid = format!("018f3c2a-7b19-7c44-9e0d-{n:012x}");
        f.insert("uuid".to_owned(), Value::String(uuid.clone()));
        f.insert(
            "blob_key".to_owned(),
            Value::String(format!("media/{uuid}.png")),
        );
        let id = site
            .store
            .create(&TypeName::from(ferropress_core::MEDIA_TYPE), f)
            .await
            .expect("seed media");
        let paths: Vec<String> = VARIANTS
            .iter()
            .map(|v| format!("/wp-content/uploads/2016/06/img{n}{v}.jpg"))
            .collect();
        ok(
            &site.state,
            &token,
            "set_media_aliases",
            json!({ "id": id.0, "aliases": paths }),
        )
        .await;
        items.push((id.0, uuid));
    }

    // Every alias reaches the live table (its feed follower applies them in place).
    let want = ITEMS * VARIANTS.len();
    for _ in 0..4000 {
        if site.state.media_aliases.len() == want {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(site.state.media_aliases.len(), want);
    for (n, (id, uuid)) in items.iter().enumerate().step_by(37) {
        for v in VARIANTS {
            let path = format!("/wp-content/uploads/2016/06/img{n}{v}.jpg");
            let (status, location, _) = site.visit(&path).await;
            assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "{path}");
            assert_eq!(location, Some(format!("/media/{uuid}")), "{path}");
        }
        let got = ok(&site.state, &token, "get_media", json!({ "id": id })).await;
        assert_eq!(got["aliases"].as_array().unwrap().len(), VARIANTS.len());
    }
    let (status, _, _) = site.visit("/wp-content/uploads/2016/06/nope.jpg").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A path one item has is refused for another, by index, not by scan.
    let taken = refused(
        &site.state,
        &token,
        "upload_media",
        json!({
            "filename": "y.png",
            "data_base64": TINY_PNG,
            "aliases": ["/wp-content/uploads/2016/06/img7-scaled.jpg"],
        }),
    )
    .await;
    assert_eq!(taken, "conflict");
    assert_eq!(
        counting.alias_scans.load(Ordering::SeqCst),
        booted_scans,
        "nothing after boot scans the alias table"
    );
}
