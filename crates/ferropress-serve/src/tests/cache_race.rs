//! A request that misses the prerender cache must never overwrite a newer render.
//!
//! The read path builds an envelope from the store and then writes it to the cache. If the
//! regen loop, or a resync, touches the same entry between that build and that write, the
//! request's render is older than what the cache should hold. Each test parks the request's
//! cache write on a gate, makes the store change and lets the regen loop (or a resync) act,
//! then releases the write and checks what the cache holds.

use crate::{AuthorDirectory, Chrome, WidgetBoard};
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{BlobKey, CellVersion, CellWrite, PrefixInvalidation};
use tokio::sync::Notify;

use super::*;

/// A [`BlobStore`] that parks the FIRST write to one chosen key until the test releases it.
/// Every other call, and every later write to that key, goes straight through.
struct GatedBlobs {
    inner: Arc<dyn BlobStore>,
    key: BlobKey,
    armed: AtomicBool,
    parked: Notify,
    release: Notify,
}

impl GatedBlobs {
    fn new(inner: Arc<dyn BlobStore>, key: BlobKey) -> Arc<Self> {
        Arc::new(Self {
            inner,
            key,
            armed: AtomicBool::new(true),
            parked: Notify::new(),
            release: Notify::new(),
        })
    }

    /// Park the caller if this is the first write to the gated key.
    async fn gate(&self, key: &BlobKey) {
        if *key == self.key && self.armed.swap(false, Ordering::SeqCst) {
            self.parked.notify_one();
            self.release.notified().await;
        }
    }
}

#[async_trait]
impl BlobStore for GatedBlobs {
    async fn put(&self, key: &BlobKey, bytes: Vec<u8>) -> CoreResult<()> {
        self.gate(key).await;
        self.inner.put(key, bytes).await
    }
    async fn get(&self, key: &BlobKey) -> CoreResult<Vec<u8>> {
        self.inner.get(key).await
    }
    async fn delete(&self, key: &BlobKey) -> CoreResult<()> {
        self.inner.delete(key).await
    }
    async fn exists(&self, key: &BlobKey) -> CoreResult<bool> {
        self.inner.exists(key).await
    }
    async fn delete_prefix(&self, prefix: &BlobKey) -> CoreResult<()> {
        self.inner.delete_prefix(prefix).await
    }
    async fn list_prefix(&self, prefix: &BlobKey) -> CoreResult<Vec<BlobKey>> {
        self.inner.list_prefix(prefix).await
    }
    async fn put_versioned(
        &self,
        key: &BlobKey,
        version: CellVersion,
        write: CellWrite,
    ) -> CoreResult<bool> {
        self.gate(key).await;
        self.inner.put_versioned(key, version, write).await
    }
    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> CoreResult<CellVersion> {
        self.inner.invalidate_prefix(prefix, how).await
    }
    async fn compact_tombstones(&self, prefix: &BlobKey, below: CellVersion) -> CoreResult<()> {
        self.inner.compact_tombstones(prefix, below).await
    }
}

/// The handles one race needs: the store, the gated cache, the engine sharing it, the theme.
struct Race {
    _tmp: tempfile::TempDir,
    store: Arc<dyn RhypeStore>,
    gate: Arc<GatedBlobs>,
    blobs: Arc<dyn BlobStore>,
    engine: ServeEngine,
    theme: Arc<ThemeEngine>,
    taxonomies: crate::TaxonomyHandle,
    content_index: crate::ContentIndexHandle,
}

impl Race {
    fn new(gated_key: BlobKey) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (store, inner, theme) = boot(tmp.path());
        let gate = GatedBlobs::new(inner, gated_key);
        let blobs: Arc<dyn BlobStore> = gate.clone();
        let taxonomies = crate::TaxonomyHandle::default();
        let content_index = crate::ContentIndexHandle::default();
        let engine = ServeEngine::new(
            Arc::clone(&store),
            Arc::clone(&blobs),
            Arc::new(NoCustomBlocks),
        )
        .with_taxonomies(taxonomies.clone())
        .with_content_index(content_index.clone());
        Self {
            _tmp: tmp,
            store,
            gate,
            blobs,
            engine,
            theme,
            taxonomies,
            content_index,
        }
    }

    /// Start a public request for `path`, the way the HTTP read path does (the cache ticket
    /// first, then the live snapshots).
    fn request(&self, path: &str) -> tokio::task::JoinHandle<crate::Resolved> {
        let store = Arc::clone(&self.store);
        let render = self.engine.prerender_cache().begin_render();
        let theme = Arc::clone(&self.theme);
        let taxonomies = self.taxonomies.current();
        let path = path.to_owned();
        tokio::spawn(async move {
            serve_path(
                &store,
                &render,
                &theme,
                &NoCustomBlocks,
                &Chrome {
                    now: 0,
                    settings: &SiteSettings::defaults(),
                    authors: &AuthorDirectory::default(),
                    menus: &crate::MenuSet::default(),
                    index: &crate::ContentIndex::default(),
                    comment_counts: &crate::CommentCounts::default(),
                    taxonomies: &taxonomies,
                    widgets: &WidgetBoard::default(),
                    features: crate::Features::default(),
                },
                &path,
            )
            .await
        })
    }

    /// Start a public request for `path` and wait until its cache write is parked.
    async fn park_request(&self, path: &str) -> tokio::task::JoinHandle<crate::Resolved> {
        let parked = self.gate.parked.notified();
        let request = self.request(path);
        parked.await;
        request
    }

    /// Serve `path` to completion: after the race, the next request must fill the cache.
    async fn serve(&self, path: &str) {
        match self
            .request(path)
            .await
            .expect("the request task completes")
        {
            crate::Resolved::Found(_) => {}
            other => panic!("the follow-up request must serve its page, got {other:?}"),
        }
    }

    /// Release the parked write and wait for the request to finish.
    async fn release(&self, request: tokio::task::JoinHandle<crate::Resolved>) {
        self.gate.release.notify_one();
        match request.await.expect("the request task completes") {
            crate::Resolved::Found(_) => {}
            other => panic!("the raced request must still serve its page, got {other:?}"),
        }
    }

    async fn apply(&self, kind: ChangeKind, type_name: &str, id: ObjectId, version: u64) {
        self.engine
            .apply_change(&change_of(kind, type_name, id.0, version))
            .await
            .expect("the change applies");
    }
}

/// The post's permalink render, raced by tagging the post.
#[tokio::test]
async fn a_miss_render_never_overwrites_the_regen_of_a_later_change() {
    let path = format!("/{SLUG}");
    let race = Race::new(cache_key(&path));
    let post = seed_post(&race.store, SLUG, Status::Published).await;

    let request = race.park_request(&path).await;
    let term = seed_term(&race.store, "tag", "rust", "Rust").await;
    link_term(&race.store, post, term).await;
    race.apply(ChangeKind::Update, POST_TYPE, post, 10).await;
    race.apply(ChangeKind::Update, ferropress_core::TERM_TYPE, term, 11)
        .await;
    race.release(request).await;

    let cached: crate::content::CachedPage =
        serde_json::from_slice(&race.blobs.get(&cache_key(&path)).await.unwrap())
            .expect("the cache holds a page envelope");
    assert_eq!(
        cached.term_ids,
        vec![term.0],
        "the request's older render overwrote the regen loop's newer one",
    );
}

/// A term archive's render, raced by a newly published member post.
#[tokio::test]
async fn a_miss_render_never_overwrites_an_archive_eviction() {
    let archive_key = crate::archive_cache_key("category/news", 1);
    let race = Race::new(archive_key.clone());
    let term = seed_term(&race.store, "category", "news", "News").await;
    let first = seed_titled_post(&race.store, "first", "First", Status::Published).await;
    link_term(&race.store, first, term).await;
    race.taxonomies
        .set(crate::load_taxonomies(&race.store).await.unwrap());

    let request = race.park_request("/category/news").await;
    let second = seed_titled_post(&race.store, "second", "Second", Status::Published).await;
    link_term(&race.store, second, term).await;
    race.apply(ChangeKind::Create, POST_TYPE, second, 10).await;
    race.apply(ChangeKind::Update, ferropress_core::TERM_TYPE, term, 11)
        .await;
    race.release(request).await;

    // The eviction leaves the entry absent; what it must never hold is the render that
    // predates the second post.
    assert!(
        race.blobs.get(&archive_key).await.is_err(),
        "the request's older archive render outlived the eviction of a newer change",
    );
    // The next request renders it fresh and caches it.
    race.serve("/category/news").await;
    let cached: crate::content::CachedTermArchive =
        serde_json::from_slice(&race.blobs.get(&archive_key).await.unwrap())
            .expect("the cache holds an archive envelope");
    assert_eq!(cached.total, 2);
}

/// A resync drops the whole cache because the feed lost changes. A render that read the
/// store before those changes must not land after the drop.
#[tokio::test]
async fn a_miss_render_never_outlives_a_resync() {
    let path = format!("/{SLUG}");
    let race = Race::new(cache_key(&path));
    let post = seed_post(&race.store, SLUG, Status::Published).await;

    let request = race.park_request(&path).await;
    // The feed misses this write: nothing is applied, the loop rebuilds instead.
    let term = seed_term(&race.store, "tag", "rust", "Rust").await;
    link_term(&race.store, post, term).await;
    race.engine.resync_all("test: feed gap").await;
    race.release(request).await;

    assert!(
        race.blobs.get(&cache_key(&path)).await.is_err(),
        "a render from before the resync outlived the resync",
    );
    // The next request renders it fresh and caches it.
    race.serve(&path).await;
    let cached: crate::content::CachedPage =
        serde_json::from_slice(&race.blobs.get(&cache_key(&path)).await.unwrap())
            .expect("the cache holds a page envelope");
    assert_eq!(cached.term_ids, vec![term.0]);
}

/// The old permalink of a renamed post, raced by the rename. The redirect the admin records
/// hides it for now, but a stale cache entry there would resurface whenever that redirect
/// goes away.
#[tokio::test]
async fn a_miss_render_never_outlives_a_move_of_its_page() {
    let old_path = format!("/{SLUG}");
    let race = Race::new(cache_key(&old_path));
    let post = seed_post(&race.store, SLUG, Status::Published).await;
    race.content_index
        .set(crate::load_content_index(&race.store).await.unwrap());

    let request = race.park_request(&old_path).await;
    let mut patch = HashMap::new();
    patch.insert("slug".to_owned(), Value::String("moved".to_owned()));
    race.store
        .update(&TypeName::from(POST_TYPE), post, patch)
        .await
        .expect("rename the post");
    let mut rename = change_of(ChangeKind::Update, POST_TYPE, post.0, 10);
    rename.fields = Some(serde_json::json!({ "slug": "moved", "status": "published" }));
    race.engine
        .apply_change(&rename)
        .await
        .expect("the change applies");
    race.release(request).await;

    assert!(
        race.blobs.get(&cache_key(&old_path)).await.is_err(),
        "the old path's render from before the move outlived the move",
    );
    let moved: crate::content::CachedPage = serde_json::from_slice(
        &race
            .blobs
            .get(&cache_key("/moved"))
            .await
            .expect("the regen loop caches the new path"),
    )
    .expect("the cache holds a page envelope");
    assert!(
        moved.body.contains(PARAGRAPH_TEXT),
        "the new path holds the moved post's render: {moved:?}"
    );
}
