//! Redirect bookkeeping seen from the store: how often a term move reads the Redirect
//! table, and what a create answers when retiring the automatic redirects at its new URL
//! faults. Runs the app over a store that counts Redirect scans and can fail Redirect
//! deletes on demand.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;
use futures_core::stream::BoxStream;

use ferropress_core::CoreError;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::Object;

use super::*;

/// The embedded store, counting scans of the Redirect table and, while armed, failing
/// every Redirect delete.
struct Interposed {
    inner: Arc<dyn RhypeStore>,
    redirect_scans: AtomicUsize,
    fail_redirect_deletes: AtomicBool,
}

impl Interposed {
    fn scans(&self) -> usize {
        self.redirect_scans.load(Ordering::SeqCst)
    }
    fn fail_redirect_deletes(&self, on: bool) {
        self.fail_redirect_deletes.store(on, Ordering::SeqCst);
    }
}

#[async_trait]
impl RhypeStore for Interposed {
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
        if t.as_str() == REDIRECT_TYPE {
            self.redirect_scans.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.scan(t).await
    }
    async fn update(&self, t: &TypeName, id: ObjectId, p: FieldMap) -> CoreResult<()> {
        self.inner.update(t, id, p).await
    }
    async fn delete(&self, t: &TypeName, id: ObjectId) -> CoreResult<()> {
        if t.as_str() == REDIRECT_TYPE && self.fail_redirect_deletes.load(Ordering::SeqCst) {
            return Err(CoreError::Store(
                "injected fault: redirect delete".to_owned(),
            ));
        }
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

/// [`boot`], over an [`Interposed`] store.
fn boot_interposed(dir: &Path) -> (Arc<Interposed>, Arc<dyn RhypeStore>, AppState) {
    let interposed = Arc::new(Interposed {
        inner: Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store")),
        redirect_scans: AtomicUsize::new(0),
        fail_redirect_deletes: AtomicBool::new(false),
    });
    let store: Arc<dyn RhypeStore> = interposed.clone();
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    let admin = AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret(SECRET)),
        bundle_dir: None,
        cookie_secure: false,
        session_ttl_ms: TTL_MS,
    };
    let state = AppState::new(Arc::clone(&store), blobs, theme).with_admin(admin);
    (interposed, store, state)
}

/// `POST /admin/api/terms`; the new term's id.
async fn create_term(state: &AppState, cookie: &str, body: serde_json::Value) -> u64 {
    let (st, json) = do_json(state, "POST", "/admin/api/terms", cookie, Some(body)).await;
    assert_eq!(st, StatusCode::OK, "create term: {json}");
    json["id"].as_u64().expect("term id")
}

/// `PUT /admin/api/terms/{id}`.
async fn update_term(state: &AppState, cookie: &str, id: u64, body: serde_json::Value) {
    let (st, json) = do_json(
        state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        cookie,
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "update term {id}: {json}");
}

/// The names of the taxonomy's terms, sorted.
async fn term_names(state: &AppState, cookie: &str, taxonomy: &str) -> Vec<String> {
    let (st, json) = do_json(
        state,
        "GET",
        &format!("/admin/api/terms?taxonomy={taxonomy}"),
        cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{json}");
    let mut names: Vec<String> = json["terms"]
        .as_array()
        .expect("terms")
        .iter()
        .map(|t| t["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    names.sort();
    names
}

/// Moving a term with one child and moving one with six read the Redirect table the same
/// number of times: the move's redirects are recorded for the whole subtree at once, not
/// once per moved term. Every moved archive still forwards.
#[tokio::test]
async fn a_subtree_move_reads_the_redirect_table_the_same_number_of_times_at_any_size() {
    let tmp = tempfile::tempdir().unwrap();
    let (interposed, store, state) = boot_interposed(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let ed = login_cookie(&state, "ed").await;

    let mut scans_per_move = Vec::new();
    for (parent, children) in [("small", 1), ("large", 6)] {
        let id = create_term(
            &state,
            &ed,
            serde_json::json!({"taxonomy": "category", "name": parent}),
        )
        .await;
        for n in 0..children {
            create_term(
                &state,
                &ed,
                serde_json::json!({"taxonomy": "category", "name": format!("{parent} {n}"), "parent": id}),
            )
            .await;
        }
        let before = interposed.scans();
        update_term(
            &state,
            &ed,
            id,
            serde_json::json!({"name": parent, "slug": format!("{parent}-moved")}),
        )
        .await;
        scans_per_move.push(interposed.scans() - before);

        let redirects = all_redirects(&store).await;
        for n in 0..children {
            let from = format!("/category/{parent}/{parent}-{n}");
            let to = format!("/category/{parent}-moved/{parent}-{n}");
            assert!(
                redirects.contains(&(from.clone(), to.clone())),
                "{from} forwards to {to}: {redirects:?}"
            );
        }
    }
    assert_eq!(
        scans_per_move[0], scans_per_move[1],
        "a move of 2 terms and a move of 7 read the Redirect table equally often"
    );
}

/// A term create whose retirement of the automatic redirects at its new URL faults answers
/// the fault and leaves no term behind; once the store recovers, the same create succeeds
/// and retires them.
#[tokio::test]
async fn a_term_create_that_faults_retiring_redirects_creates_no_term() {
    let tmp = tempfile::tempdir().unwrap();
    let (interposed, store, state) = boot_interposed(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    // `News` renamed away leaves automatic redirects from `/tag/news`.
    let id = create_term(
        &state,
        &ed,
        serde_json::json!({"taxonomy": "tag", "name": "News"}),
    )
    .await;
    update_term(
        &state,
        &ed,
        id,
        serde_json::json!({"name": "Old news", "slug": "old-news"}),
    )
    .await;
    assert!(
        all_redirects(&store)
            .await
            .iter()
            .any(|(from, _)| from == "/tag/news")
    );

    interposed.fail_redirect_deletes(true);
    let (st, json) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "News"})),
    )
    .await;
    interposed.fail_redirect_deletes(false);
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "{json}");
    assert_eq!(
        term_names(&state, &ed, "tag").await,
        ["Old news"],
        "the faulted create left no term"
    );

    create_term(
        &state,
        &ed,
        serde_json::json!({"taxonomy": "tag", "name": "News"}),
    )
    .await;
    assert_eq!(term_names(&state, &ed, "tag").await, ["News", "Old news"]);
    assert!(
        !all_redirects(&store)
            .await
            .iter()
            .any(|(from, _)| from == "/tag/news"),
        "the new archive's URL is no redirect source"
    );
}

/// The same for a post create and a page create at a path a renamed post or page left an
/// automatic redirect at: the fault is answered and nothing is created.
#[tokio::test]
async fn a_content_create_that_faults_retiring_redirects_creates_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (interposed, store, state) = boot_interposed(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;

    // A post moved from `hello` and a page moved from `about` leave redirects there.
    let post = seed_post(&store, "hello", Status::Draft).await;
    let (st, json) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("hello-again", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{json}");
    let (st, page) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({"title": "About", "slug": "about", "block_tree": one_paragraph("x")})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page}");
    let page_id = page["id"].as_u64().unwrap();
    let (st, json) = do_json(
        &state,
        "GET",
        &format!("/admin/api/pages/{page_id}"),
        &ed,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{json}");
    let mut moved = json.clone();
    moved["slug"] = serde_json::json!("about-us");
    let (st, json) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{page_id}"),
        &ed,
        Some(moved),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{json}");
    let froms: Vec<String> = all_redirects(&store)
        .await
        .into_iter()
        .map(|(f, _)| f)
        .collect();
    assert!(
        froms.contains(&"/hello".to_owned()) && froms.contains(&"/about".to_owned()),
        "{froms:?}"
    );

    interposed.fail_redirect_deletes(true);
    let (st, json) = do_create(
        &state,
        &ed,
        serde_json::json!({"title": "Hello", "slug": "hello", "block_tree": one_paragraph("x")}),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "post create: {json}");
    let (st, json) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({"title": "About", "slug": "about", "block_tree": one_paragraph("x")})),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR, "page create: {json}");
    interposed.fail_redirect_deletes(false);

    let posts = store.scan(&TypeName::from(POST_TYPE)).await.expect("posts");
    assert_eq!(posts.len(), 1, "only the moved post exists");
    let pages = store.scan(&TypeName::from(PAGE_TYPE)).await.expect("pages");
    assert_eq!(pages.len(), 1, "only the moved page exists");

    // Recovered, both creates go through.
    let (st, json) = do_create(
        &state,
        &ed,
        serde_json::json!({"title": "Hello", "slug": "hello", "block_tree": one_paragraph("x")}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "post create: {json}");
    let (st, json) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({"title": "About", "slug": "about", "block_tree": one_paragraph("x")})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "page create: {json}");
}
