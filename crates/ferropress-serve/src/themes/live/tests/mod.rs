//! Serving stored theme revisions, end to end: instances over one store, each with its own
//! themes dir, theme handle and regen loop running off the store's real change feed, and the
//! stored-theme service's real publish path (validation gate included) writing to that store.
//!
//! A test changes the store the way the admin or a deploy does, then waits for each instance
//! to serve the change ([`wait_until`]), so what is proven is what a reader of that instance
//! gets, not that some internal map was updated.

mod deleted;
mod dev_reload;
mod fallback;
mod host_busy;
mod loading;
mod per_theme;
mod reloading;
mod serving;
mod store_down;

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_core::{BlockTree, POST_TYPE, SETTING_TYPE, Status};
use ferropress_render::NoCustomBlocks;

use super::{LiveStatus, LiveThemes};
use crate::themes::files::ThemeFiles;
use crate::themes::stored::tests::{Harness, THEME, theme_files, write};
use crate::themes::stored::{Revision, RevisionMeta, Source, StateChange, StoredThemes, Tree};
use crate::themes::{ThemeHandle, ThemeRegistry};
use crate::{Resolved, ServeEngine};

/// How long a test waits for an instance to serve a change before failing. Long enough for
/// the missing-bytes retries' first four delays (about five seconds in all).
const WAIT: Duration = Duration::from_secs(15);
/// How often [`wait_until`] re-checks.
const POLL: Duration = Duration::from_millis(10);

/// The stylesheet's path under the theme's `assets/`, as a template's `asset_url` names it.
const CSS_ASSET: &str = "css/site.css";

/// Re-run `probe` until it yields `Some`, and return that value. Panics naming `what` when
/// nothing has produced it within [`WAIT`].
async fn wait_until<T, F, Fut>(what: &str, mut probe: F) -> T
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

/// A themes dir holding theme [`THEME`] as its files ship (the fixture tree), and selecting
/// it: the folder every instance of a test boots from.
struct Image {
    dir: tempfile::TempDir,
}

impl Image {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("themes dir");
        for (path, bytes) in theme_files(THEME).into_map() {
            let file = dir.path().join(THEME).join(&path);
            std::fs::create_dir_all(file.parent().expect("a file has a parent"))
                .expect("create the theme's folders");
            std::fs::write(&file, bytes).expect("write a theme file");
        }
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }
}

/// One server instance: its own themes registry (from an [`Image`]), theme handle, page
/// cache and regen loop, over the harness's shared store and theme blobs.
struct Instance {
    store: Arc<dyn RhypeStore>,
    handle: ThemeHandle,
    live: LiveThemes,
    engine: Arc<ServeEngine>,
    regen: tokio::task::JoinHandle<()>,
    _cache: tempfile::TempDir,
}

impl Instance {
    /// Boot an instance the way the composition root does: build the handle from the themes
    /// dir, serve every stored live revision, then subscribe and run the regen loop.
    async fn start(h: &Harness, themes_dir: &Path) -> Self {
        let registry = ThemeRegistry::load_dir(themes_dir);
        let handle = ThemeHandle::new(registry, THEME).expect("the theme builds");
        let live = LiveThemes::new(
            StoredThemes::new(h.store.clone(), h.blobs.clone()),
            handle.clone(),
        );
        // Each instance caches pages in its own blob store, so the shared theme blobs count
        // only theme reads.
        let cache = tempfile::tempdir().expect("cache dir");
        let engine = Arc::new(
            ServeEngine::new(
                h.store.clone(),
                Arc::new(LocalFsBlobStore::new(cache.path().join("blobs"))),
                Arc::new(NoCustomBlocks),
            )
            .with_theme(handle.clone())
            .with_live_themes(live.clone()),
        );
        let feed = engine
            .start_regen()
            .await
            .expect("the regen loop subscribes and loads the live themes");
        let running = Arc::clone(&engine);
        let regen = tokio::spawn(async move {
            running
                .run_regen(feed)
                .await
                .expect("the regen loop runs until its feed ends");
        });
        Self {
            store: h.store.clone(),
            handle,
            live,
            engine,
            regen,
            _cache: cache,
        }
    }

    /// Serve `path` the way the HTTP page route does: one [`serving`](ThemeHandle::serving)
    /// read, then the render (with its fallback).
    async fn serve(&self, h: &Harness, path: &str) -> Resolved {
        let ticket = self.engine.prerender_cache().begin_render();
        self.handle
            .serving()
            .serve_path(
                &self.store,
                &ticket,
                &NoCustomBlocks,
                &h.site.chrome.chrome(),
                path,
            )
            .await
    }

    /// The page at `path`; panics unless it is found.
    async fn html(&self, h: &Harness, path: &str) -> String {
        match self.serve(h, path).await {
            Resolved::Found(html) => html,
            other => panic!("expected {path} to be served, got {other:?}"),
        }
    }

    /// The site's not-found page for `path`, as the HTTP 404 handler renders it.
    async fn not_found(&self, h: &Harness, path: &str) -> String {
        self.handle
            .serving()
            .render_not_found(&h.site.chrome.chrome(), path)
            .await
    }

    /// What this instance serves for [`THEME`].
    fn status(&self) -> Option<LiveStatus> {
        self.handle.live_status(THEME)
    }

    /// Wait until this instance serves live revision `live` (as revision `served`).
    async fn wait_serving(&self, live: u64, served: Option<u64>) -> LiveStatus {
        wait_until(
            &format!("the instance serves r{live} as {served:?}"),
            || async {
                self.status()
                    .filter(|s| s.live == live && s.served == served)
            },
        )
        .await
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.regen.abort();
    }
}

/// The asset version a page links its stylesheet under.
fn css_version(html: &str) -> String {
    let marker = format!("/_fp/theme/{THEME}/");
    let start = html.find(&marker).expect("the page links a theme asset") + marker.len();
    let rest = &html[start..];
    rest[..rest.find('/').expect("a version segment")].to_owned()
}

/// The stylesheet bytes an instance serves under `version`, and whether that version is
/// current there.
fn css_at(instance: &Instance, version: &str) -> (Vec<u8>, bool) {
    let served = instance
        .handle
        .asset_for(THEME, version, CSS_ASSET)
        .expect("the theme has its stylesheet");
    (served.asset.bytes.to_vec(), served.current)
}

/// Publish, through the service's real path (draft, validation gate, commit), `changes` to
/// [`THEME`] as the harness's administrator.
async fn publish(h: &Harness, changes: &[(&str, &str)], message: &str) -> Revision {
    let writes: Vec<_> = changes.iter().map(|(p, t)| write(p, t)).collect();
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &writes)
        .await
        .expect("write the draft");
    h.themes
        .publish(&h.admin, THEME, draft.version, message, &h.site)
        .await
        .expect("publish")
        .revision
}

/// The fixture tree with `changes` applied.
fn files_with(changes: &[(&str, &[u8])]) -> ThemeFiles {
    let mut files = theme_files(THEME).into_map();
    for (path, bytes) in changes {
        files.insert((*path).to_owned(), bytes.to_vec());
    }
    ThemeFiles::new(files).expect("a valid tree")
}

/// Commit `files` as [`THEME`]'s next live revision directly, bypassing the gate (a tree the
/// gate would refuse, or one written by an older binary), with the bytes of every blob whose
/// hash is not in `withhold` stored after the commit.
async fn commit_tree(h: &Harness, files: &ThemeFiles, withhold: &[&str]) -> Revision {
    let state = h.state(THEME).await;
    let tree = Tree::of_files(files);
    let bytes: BTreeMap<String, Vec<u8>> = tree
        .iter()
        .filter(|(_, entry)| !withhold.contains(&entry.sha256.as_str()))
        .map(|(path, entry)| {
            (
                entry.sha256.clone(),
                files.get(path).expect("the tree's file").to_vec(),
            )
        })
        .collect();
    h.themes
        .commit_revision(
            &state,
            tree,
            RevisionMeta::system(Source::Deploy, &state.newest_base, "direct"),
            StateChange::default(),
            None,
            &bytes,
        )
        .await
        .expect("commit the revision")
}

/// Seed a published post titled `title` at `/<slug>`, with an empty body.
async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str, title: &str) {
    let body = BlockTree::from_blocks(Vec::new())
        .to_json_value()
        .expect("an empty body serializes");
    let fields: HashMap<String, Value> = HashMap::from([
        ("slug".to_owned(), Value::String(slug.to_owned())),
        (
            "status".to_owned(),
            Value::String(Status::Published.as_str().to_owned()),
        ),
        ("title".to_owned(), Value::String(title.to_owned())),
        ("post_type".to_owned(), Value::String("post".to_owned())),
        ("block_tree".to_owned(), Value::Json(body)),
    ]);
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seed the post");
}

/// Select [`THEME`] as the site's theme, as the admin's appearance screen stores it.
async fn select_theme(store: &Arc<dyn RhypeStore>) {
    let fields: HashMap<String, Value> = HashMap::from([
        (
            "key".to_owned(),
            Value::String("appearance.theme".to_owned()),
        ),
        ("value".to_owned(), Value::String(format!("\"{THEME}\""))),
        ("autoload".to_owned(), Value::Bool(true)),
    ]);
    store
        .create(&TypeName::from(SETTING_TYPE), fields)
        .await
        .expect("seed the theme setting");
}

/// A harness whose site selects [`THEME`], with its lineage started (r1 = the fixture tree,
/// exactly the [`Image`]'s folder).
async fn started() -> Harness {
    let h = Harness::embedded().await;
    select_theme(&h.store).await;
    h.start(THEME).await;
    h
}
