//! A running site for the live regen tests: a real embedded store and local-FS cache, the
//! engine wired with every live handle the composition root wires, and the regen loop
//! running off the store's real change feed.
//!
//! Tests drive it the way the admin and a reader do: write to the store, then read the
//! served page with [`LiveSite::html`] until it shows the change ([`wait_until`]). That
//! proves what a reader sees went from the old content to the new, which a check that a
//! cache key exists cannot.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use ferropress_core::ports::BlobKey;

use super::*;
use crate::{ContentIndexHandle, MenuHandle, RegenFeed, Resolved, TaxonomyHandle, WidgetHandle};

/// How long a test waits for the regen loop to apply a change before failing.
const WAIT: Duration = Duration::from_secs(10);
/// How often [`wait_until`] re-checks.
const POLL: Duration = Duration::from_millis(10);

/// Re-run `probe` until it yields `Some`, and return that value. Panics naming `what` when
/// the regen loop has not produced it within [`WAIT`].
pub(super) async fn wait_until<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(found) = probe().await {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {WAIT:?} waiting until {what}"
        );
        tokio::time::sleep(POLL).await;
    }
}

/// A store, a cache and a serve engine wired like `ferropress-server`'s, with its regen loop
/// running once [`start`](Self::start) returns.
pub(super) struct LiveSite {
    _tmp: tempfile::TempDir,
    pub(super) store: Arc<dyn RhypeStore>,
    pub(super) blobs: Arc<dyn BlobStore>,
    pub(super) theme: Arc<ThemeEngine>,
    pub(super) engine: Arc<ServeEngine>,
    settings: SettingsHandle,
    authors: AuthorsHandle,
    menus: MenuHandle,
    content_index: ContentIndexHandle,
    pub(super) comment_counts: crate::CommentCountsHandle,
    taxonomies: TaxonomyHandle,
    pub(super) widgets: WidgetHandle,
    /// When pages are served; the system clock unless [`with_clock`](Self::with_clock) sets it.
    clock: crate::Clock,
    regen: Option<tokio::task::JoinHandle<()>>,
    /// The feed [`load`](Self::load) opened, held so the cache stays live (a dropped
    /// feed marks the loop ended) while the test applies changes by hand.
    loaded: Option<RegenFeed>,
}

impl LiveSite {
    /// An empty site whose regen loop is not running yet: seed the store, then
    /// [`start`](Self::start).
    pub(super) fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (store, blobs, theme) = boot(tmp.path());
        let settings = SettingsHandle::default();
        let authors = AuthorsHandle::default();
        let menus = MenuHandle::default();
        let content_index = ContentIndexHandle::default();
        let comment_counts = crate::CommentCountsHandle::default();
        let taxonomies = TaxonomyHandle::default();
        let widgets = WidgetHandle::default();
        let engine = Arc::new(
            ServeEngine::new(
                Arc::clone(&store),
                Arc::clone(&blobs),
                Arc::new(NoCustomBlocks),
            )
            .with_settings(settings.clone())
            .with_authors(authors.clone())
            .with_menus(menus.clone())
            .with_content_index(content_index.clone())
            .with_comment_counts(comment_counts.clone())
            .with_taxonomies(taxonomies.clone())
            .with_widgets(widgets.clone()),
        );
        Self {
            _tmp: tmp,
            store,
            blobs,
            theme,
            engine,
            settings,
            authors,
            menus,
            content_index,
            comment_counts,
            taxonomies,
            widgets,
            clock: crate::Clock::system(),
            regen: None,
            loaded: None,
        }
    }

    /// This site rendered with `theme` in place of the built-in one.
    pub(super) fn with_theme(mut self, theme: ThemeEngine) -> Self {
        self.theme = Arc::new(theme);
        self
    }

    /// This site served by `clock` in place of the system's.
    pub(super) fn with_clock(mut self, clock: crate::Clock) -> Self {
        self.clock = clock;
        self
    }

    /// The live chrome snapshots, taken as a request takes them.
    pub(super) fn snapshot(&self) -> crate::ChromeSnapshot {
        crate::ChromeSnapshot {
            now: self.clock.now_millis(),
            settings: self.settings.current(),
            authors: self.authors.current(),
            menus: self.menus.current(),
            index: self.content_index.current(),
            comment_counts: self.comment_counts.current(),
            taxonomies: self.taxonomies.current(),
            widgets: self.widgets.current(),
            features: crate::Features::default(),
        }
    }

    /// Start the regen loop the way the composition root does: await
    /// [`start_regen`](ServeEngine::start_regen) (subscribed, live state loaded), then
    /// spawn [`run_regen`](ServeEngine::run_regen). Every store write after this returns
    /// reaches the loop; no test has to race the subscription.
    pub(super) async fn start(&mut self) {
        let feed = self
            .engine
            .start_regen()
            .await
            .expect("the regen loop subscribes and loads its state");
        let engine = Arc::clone(&self.engine);
        self.regen = Some(tokio::spawn(async move {
            engine
                .run_regen(feed)
                .await
                .expect("the regen loop runs until its feed ends");
        }));
    }

    /// Load the live state the way [`start`](Self::start) does, without running the loop:
    /// the test then applies the changes it chooses with
    /// [`apply_change`](ServeEngine::apply_change).
    pub(super) async fn load(&mut self) {
        let feed = self
            .engine
            .start_regen()
            .await
            .expect("the live state loads");
        self.loaded = Some(feed);
    }

    /// Stop the regen loop and wait for it to be gone.
    pub(super) async fn stop(&mut self) {
        if let Some(handle) = self.regen.take() {
            handle.abort();
            let _ = handle.await;
        }
    }

    /// Serve `path` the way the HTTP read path does: take the cache ticket first, then the
    /// live snapshots, then render (or hit the cache).
    pub(super) async fn serve(&self, path: &str) -> Resolved {
        let ticket = self.engine.prerender_cache().begin_render();
        serve_path(
            &self.store,
            &ticket,
            &self.theme,
            &NoCustomBlocks,
            &self.snapshot().chrome(),
            path,
        )
        .await
    }

    /// The HTML a reader gets at `path`; panics unless the page is found.
    pub(super) async fn html(&self, path: &str) -> String {
        match self.serve(path).await {
            Resolved::Found(html) => html,
            other => panic!("expected {path} to be served, got {other:?}"),
        }
    }

    /// The HTML at `path` once it satisfies `ready`, re-serving until it does.
    pub(super) async fn html_once(
        &self,
        path: &str,
        what: &str,
        ready: impl Fn(&str) -> bool,
    ) -> String {
        let ready = &ready;
        wait_until(what, move || async move {
            match self.serve(path).await {
                Resolved::Found(html) if ready(&html) => Some(html),
                _ => None,
            }
        })
        .await
    }

    /// Every file of the prerender cache, by its path in the blob directory: its bytes and when it was written.
    pub(super) fn cache_files(&self) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
        let mut files = BTreeMap::new();
        let root = self._tmp.path().join("blobs");
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).expect("read the cache dir") {
                let entry = entry.expect("a cache dir entry");
                if entry.file_type().expect("file type").is_dir() {
                    dirs.push(entry.path());
                } else {
                    let bytes = std::fs::read(entry.path()).expect("read a cache file");
                    let written = entry.metadata().and_then(|m| m.modified()).expect("mtime");
                    let path = entry.path();
                    let key = path.strip_prefix(&root).expect("under the blobs");
                    files.insert(key.to_owned(), (bytes, written));
                }
            }
        }
        files
    }

    /// The cache entry at `key` decoded as `T`, or `None` when the cell holds no bytes (never
    /// filled, evicted, or invalidated).
    pub(super) async fn cached<T: serde::de::DeserializeOwned>(&self, key: &BlobKey) -> Option<T> {
        let bytes = self.blobs.get(key).await.ok()?;
        Some(serde_json::from_slice(&bytes).expect("a cache entry decodes as its envelope"))
    }

    /// The cache entry at `key` once it decodes to a `T` satisfying `ready`.
    pub(super) async fn cached_once<T: serde::de::DeserializeOwned>(
        &self,
        key: &BlobKey,
        what: &str,
        ready: impl Fn(&T) -> bool,
    ) -> T {
        let ready = &ready;
        wait_until(what, move || async move {
            self.cached::<T>(key).await.filter(|found| ready(found))
        })
        .await
    }

    /// Wait until the cache cell at `key` holds no bytes (evicted or invalidated).
    pub(super) async fn evicted(&self, key: &BlobKey, what: &str) {
        wait_until(what, move || async move {
            self.blobs.get(key).await.is_err().then_some(())
        })
        .await;
    }

    /// Merge `patch` into the object, as an admin save does.
    pub(super) async fn update(&self, type_name: &str, id: ObjectId, patch: Vec<(&str, Value)>) {
        let patch: HashMap<String, Value> =
            patch.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        self.store
            .update(&TypeName::from(type_name), id, patch)
            .await
            .expect("store update");
    }
}

impl Drop for LiveSite {
    fn drop(&mut self) {
        if let Some(handle) = self.regen.take() {
            handle.abort();
        }
    }
}

/// A one-paragraph block tree holding `text`, as the editor saves it.
pub(super) fn paragraph(text: &str) -> Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000LIVE".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }]);
    Value::Json(tree.to_json_value().expect("block tree serializes"))
}

/// A listing row's headline link as the default theme renders it (MiniJinja escapes the
/// `/` in an attribute as `&#x2f;`).
pub(super) fn row_link(href: &str, title: &str) -> String {
    format!(r#"<a href="{}">{title}</a>"#, href.replace('/', "&#x2f;"))
}
