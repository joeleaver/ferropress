//! The site offers search only when the server can answer it: the theme's masthead box and
//! the Search widget follow the store's [`RhypeStore::semantic_search`], carried to templates
//! as `features.search`. Without a backend there is no box at all (it could only ever answer
//! "unavailable"); with one, both mount the search island.

use async_trait::async_trait;
use futures_core::stream::BoxStream;

use super::*;
use crate::widgets::load_widget_board;
use crate::{Chrome, Features, WidgetBoard};
use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object};

/// The embedded store, reporting that it answers semantic search — as the remote store does.
/// Only the capability differs; every verb is the real store's.
struct SearchingStore(Arc<dyn RhypeStore>);

#[async_trait]
impl RhypeStore for SearchingStore {
    async fn create(&self, t: &TypeName, f: FieldMap) -> CoreResult<ObjectId> {
        self.0.create(t, f).await
    }
    async fn create_batch(&self, t: &TypeName, r: Vec<FieldMap>) -> CoreResult<Vec<ObjectId>> {
        self.0.create_batch(t, r).await
    }
    async fn get(&self, t: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.0.get(t, id).await
    }
    async fn get_many(&self, t: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.0.get_many(t, ids).await
    }
    async fn scan(&self, t: &TypeName) -> CoreResult<Vec<Object>> {
        self.0.scan(t).await
    }
    async fn update(&self, t: &TypeName, id: ObjectId, p: FieldMap) -> CoreResult<()> {
        self.0.update(t, id, p).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.0.transaction(txn).await
    }
    async fn delete(&self, t: &TypeName, id: ObjectId) -> CoreResult<()> {
        self.0.delete(t, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, f: FieldMap) -> CoreResult<()> {
        self.0.link(from, to, f).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.0.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.0.get_links(from).await
    }
    async fn get_links_many(
        &self,
        t: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.0.get_links_many(t, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.0.filter(spec).await
    }
    async fn vector_search(&self, q: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.0.vector_search(q).await
    }
    fn semantic_search(&self) -> bool {
        true
    }
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.0.head_version().await
    }
    async fn subscribe(&self, f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.0.subscribe(f).await
    }
}

/// Serve `path` from the built-in theme with `features`, expecting a page.
async fn page(dir: &Path, path: &str, features: Features) -> String {
    let (store, blobs, theme) = boot(dir);
    seed_post(&store, SLUG, Status::Published).await;
    let resolved = serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features,
        },
        path,
    )
    .await;
    match resolved {
        crate::Resolved::Found(html) => html,
        other => panic!("{path}: expected a page, got {other:?}"),
    }
}

/// The masthead mounts `#fp-search` on every page shape exactly when search is available.
#[tokio::test]
async fn the_builtin_masthead_offers_search_only_when_the_server_has_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let single = format!("/{SLUG}");
    for path in ["/", single.as_str()] {
        let on = page(&tmp.path().join("on"), path, Features { search: true }).await;
        assert!(
            on.contains(r#"<div id="fp-search"></div>"#),
            "{path}: search available, so the masthead mounts it; was:\n{on}"
        );
        let off = page(&tmp.path().join("off"), path, Features { search: false }).await;
        assert!(
            !off.contains(r#"id="fp-search""#),
            "{path}: no search backend, so no search box; was:\n{off}"
        );
    }

    // The themed 404 shares the chrome, and follows the same fact.
    let theme = content::default_theme().expect("default theme builds");
    for search in [true, false] {
        let html = crate::render_not_found(
            &theme,
            &Chrome {
                settings: &SiteSettings::defaults(),
                authors: &AuthorDirectory::default(),
                menus: &crate::MenuSet::default(),
                index: &crate::ContentIndex::default(),
                comment_counts: &crate::CommentCounts::default(),
                taxonomies: &crate::TaxonomySet::default(),
                widgets: &WidgetBoard::default(),
                features: Features { search },
            },
            "/missing",
        )
        .await;
        assert_eq!(
            html.contains(r#"id="fp-search""#),
            search,
            "404 with search={search}; was:\n{html}"
        );
    }
}

/// A placed Search widget mounts the island only on a store that searches; on the embedded
/// store (no vectorizer) it renders nothing, so its area holds no empty "unavailable" box.
#[tokio::test]
async fn the_search_widget_renders_only_when_the_store_searches() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (embedded, _blobs, _theme) = boot(tmp.path());
    super::widgets::seed_widget(
        &embedded,
        "sidebar",
        0,
        "search",
        "Find",
        serde_json::json!({}),
    )
    .await;

    let off = load_widget_board(&embedded).await.expect("board loads");
    assert!(
        off.areas().get("sidebar").is_none_or(Vec::is_empty),
        "no search backend: the Search widget renders nothing; got {:?}",
        off.areas()
    );

    let searching: Arc<dyn RhypeStore> = Arc::new(SearchingStore(embedded));
    let on = load_widget_board(&searching).await.expect("board loads");
    let sidebar = on.areas().get("sidebar").expect("the widget renders");
    assert_eq!(sidebar.len(), 1);
    assert!(
        sidebar[0].html.contains(r#"data-fp-island="search""#),
        "search available: the widget mounts the island; was {}",
        sidebar[0].html
    );
}
