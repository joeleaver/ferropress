//! A LIVE site for end-to-end tests: the composition root's wiring (`ferropress-server`'s
//! `main`), minus the socket. One store and blob dir; the shared live handles; a
//! `ServeEngine` whose regen loop runs off the real change feed and shares its prerender
//! cache with the `AppState`; and the admin API mounted. A test can then write through the
//! admin API and read the public site as a visitor would, cache and regeneration included.
//!
//! The plain [`boot_state`](super::boot_state) has no regen loop, so a page it caches is
//! never evicted. That suits single-read tests; anything that changes content and reads it
//! again belongs here.

use std::time::Duration;

use ferropress_auth::SigningKey;
use ferropress_core::value::now_millis;
use ferropress_render::NoCustomBlocks;
use ferropress_serve::{
    ContentIndexHandle, ImportedLinksHandle, MediaAliasHandle, MenuHandle, RedirectHandle,
    ResyncBackoff, SearchIndexHandle, ServeEngine, SettingsHandle, SiteFileHandle, TaxonomyHandle,
    WidgetHandle, load_content_index, load_menus, load_redirects, load_site_settings,
    load_taxonomies, load_widget_board,
};

use super::*;
use crate::admin::AdminConfig;

/// The password every seeded admin user logs in with.
const PASSWORD: &str = "correct horse battery staple";

/// A running site: the store (to seed or inspect rows), the state the router serves, and
/// the regen task, stopped when the site is dropped.
pub(crate) struct LiveSite {
    pub store: Arc<dyn RhypeStore>,
    pub state: AppState,
    regen: tokio::task::JoinHandle<()>,
}

impl Drop for LiveSite {
    fn drop(&mut self) {
        self.regen.abort();
    }
}

/// Boot a live site on a fresh in-memory store, with its blobs under `dir`, wired exactly as
/// `ferropress-server` wires one: seed every live handle from the store, share each with both
/// the regen loop and the read path, await `start_regen` (so nothing is served before the
/// state is current), then spawn `run_regen`. Seed content through the returned site's store.
pub(crate) async fn boot_live(dir: &Path) -> LiveSite {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    boot_live_over(dir, store).await
}

/// [`boot_live`] over an already-open store (so a test can seed it first).
pub(super) async fn boot_live_over(dir: &Path, store: Arc<dyn RhypeStore>) -> LiveSite {
    boot_live_with_backoff(dir, store, ResyncBackoff::default()).await
}

/// [`boot_live_over`] with the gap rebuild retrying on `backoff` (a test that makes a
/// rebuild fail can then reach a stall without waiting seconds for it).
pub(super) async fn boot_live_with_backoff(
    dir: &Path,
    store: Arc<dyn RhypeStore>,
    backoff: ResyncBackoff,
) -> LiveSite {
    let blobs: Arc<dyn ferropress_core::ports::BlobStore> =
        Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("default theme builds");
    let settings = SettingsHandle::new(load_site_settings(&store).await.expect("settings"));
    let authors = AuthorsHandle::new(load_author_directory(&store).await.expect("authors"));
    let redirects = RedirectHandle::new(load_redirects(&store).await.expect("redirects"));
    // Loaded by `start_regen` (below), after it opens the table's own feed, as in the server.
    let media_aliases = MediaAliasHandle::default();
    let site_files = SiteFileHandle::default();
    let imported_links = ImportedLinksHandle::default();
    let search_index = SearchIndexHandle::default();
    let comment_counts = ferropress_serve::CommentCountsHandle::default();
    let menus = MenuHandle::new(load_menus(&store).await.expect("menus"));
    let content_index =
        ContentIndexHandle::new(load_content_index(&store).await.expect("content index"));
    let taxonomies = TaxonomyHandle::new(load_taxonomies(&store).await.expect("taxonomies"));
    let widgets = WidgetHandle::new(load_widget_board(&store).await.expect("widget board"));

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(settings.clone())
    .with_authors(authors.clone())
    .with_redirects(redirects.clone())
    .with_media_aliases(media_aliases.clone())
    .with_site_files(site_files.clone())
    .with_imported_links(imported_links.clone())
    .with_theme(theme.clone())
    .with_menus(menus.clone())
    .with_content_index(content_index.clone())
    .with_search_index(search_index.clone())
    .with_comment_counts(comment_counts.clone())
    .with_taxonomies(taxonomies.clone())
    .with_widgets(widgets.clone())
    .with_resync_backoff(backoff);

    let state = AppState::new(Arc::clone(&store), Arc::clone(&blobs), theme)
        .with_prerender_cache(engine.prerender_cache().clone())
        .with_settings(settings)
        .with_authors(authors)
        .with_redirects(redirects)
        .with_media_aliases(media_aliases)
        .with_site_files(site_files)
        .with_imported_links(imported_links)
        .with_menus(menus)
        .with_content_index(content_index)
        .with_search_index(search_index)
        .with_comment_counts(comment_counts)
        .with_taxonomies(taxonomies)
        .with_widgets(widgets)
        .with_admin(AdminConfig {
            signing_key: Arc::new(SigningKey::derive_from_secret("live-site-test-secret")),
            bundle_dir: None,
            cookie_secure: false,
            session_ttl_ms: 60 * 60 * 1000,
        });

    let engine = Arc::new(engine);
    let feed = engine.start_regen().await.expect("start the regen loop");
    let regen = tokio::spawn(async move {
        engine.run_regen(feed).await.expect("regen loop");
    });
    LiveSite {
        store,
        state,
        regen,
    }
}

impl LiveSite {
    /// Stop the regen loop the way a crashed task stops it (dropped mid-await), and wait
    /// until it is gone.
    pub async fn end_regen(&mut self) {
        self.regen.abort();
        let _ = (&mut self.regen).await;
    }

    /// Seed an administrator `slug` and log them in; returns the session cookie pair.
    pub async fn admin_session(&self, slug: &str) -> String {
        self.session_as(slug, "administrator").await
    }

    /// Seed a user `slug` with `role` and log them in; returns the session cookie pair.
    pub async fn session_as(&self, slug: &str, role: &str) -> String {
        let mut f: HashMap<String, Value> = HashMap::new();
        f.insert("slug".to_owned(), Value::String(slug.to_owned()));
        f.insert(
            "email".to_owned(),
            Value::String(format!("{slug}@example.test")),
        );
        f.insert("uuid".to_owned(), Value::String(format!("uuid-{slug}")));
        f.insert("display_name".to_owned(), Value::String(slug.to_owned()));
        f.insert("role".to_owned(), Value::String(role.to_owned()));
        f.insert(
            "password_hash".to_owned(),
            Value::String(crate::test_hash::seeded_hash(PASSWORD)),
        );
        f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
        self.store
            .create(&TypeName::from(USER_TYPE), f)
            .await
            .expect("seed user");

        let request = Request::builder()
            .method("POST")
            .uri("/admin/api/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({ "username": slug, "password": PASSWORD }).to_string(),
            ))
            .expect("request builds");
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .expect("router is infallible");
        assert_eq!(response.status(), StatusCode::OK, "login must succeed");
        let set_cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .expect("login sets a session cookie");
        set_cookie
            .split(';')
            .next()
            .expect("cookie pair")
            .to_owned()
    }

    /// One authenticated admin-API JSON request → (status, JSON body).
    pub async fn admin(
        &self,
        method: &str,
        uri: &str,
        cookie: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request builds");
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .expect("router is infallible");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body collects");
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    /// One anonymous public GET → (status, `Location` header, body).
    pub async fn visit(&self, path: &str) -> (StatusCode, Option<String>, String) {
        let request = Request::builder()
            .uri(path)
            .body(Body::empty())
            .expect("request builds");
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .expect("router is infallible");
        let status = response.status();
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body collects");
        (
            status,
            location,
            String::from_utf8(bytes.to_vec()).expect("utf-8 body"),
        )
    }

    /// GET `path` until `accept` holds for its (status, body), and return that body. The regen
    /// loop applies a write asynchronously, so a public read right after an admin write may
    /// briefly see the previous version; what must never happen is the old version sticking.
    /// Panics with the last response after a bounded wait (20 s, generous for a loaded CI runner).
    pub async fn visit_until(
        &self,
        path: &str,
        what: &str,
        accept: impl Fn(StatusCode, &str) -> bool,
    ) -> String {
        let mut last = (StatusCode::OK, String::new());
        for _ in 0..4000 {
            let (status, _, body) = self.visit(path).await;
            if accept(status, &body) {
                return body;
            }
            last = (status, body);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!(
            "GET {path}: timed out waiting for {what}; last answer {}:\n{}",
            last.0, last.1
        );
    }
}

/// Undo the HTML escaping the theme applies to text and attribute values (MiniJinja's set:
/// `&`, `<`, `>`, `"`, `'`, `/`), so a test compares the values a browser would see.
pub(crate) fn unescape_html(s: &str) -> String {
    s.replace("&#x2f;", "/")
        .replace("&#x27;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The `(href, title)` of each post row a listing (front page, archive) shows, in order, as a
/// browser reads them (unescaped). Reads the built-in theme's row markup:
/// `<h2 class="proof__title"><a href="…">…</a></h2>`.
pub(super) fn listed_posts(body: &str) -> Vec<(String, String)> {
    const OPEN: &str = "<h2 class=\"proof__title\"><a href=\"";
    body.split(OPEN)
        .skip(1)
        .map(|row| {
            let (href, rest) = row.split_once("\">").expect("row href");
            let (title, _) = rest.split_once("</a>").expect("row title");
            (unescape_html(href), unescape_html(title))
        })
        .collect()
}

/// The `href` of a listing's "older posts" pager link, unescaped, if it has one.
pub(super) fn older_page_link(body: &str) -> Option<String> {
    let (before, _) = body.split_once("\" data-fp-next>")?;
    let (_, href) = before.rsplit_once("href=\"")?;
    Some(unescape_html(href))
}
