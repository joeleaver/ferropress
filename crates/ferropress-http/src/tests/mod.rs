//! End-to-end integration test for the v1 SSR-on-demand serving path.
//!
//! Proves the WHOLE pipeline the running server uses — `store -> render -> theme
//! -> http` — with a real embedded store, by driving the EXACT [`router`](crate::router)
//! the server serves (no socket: `tower`'s `oneshot` feeds a synthetic request
//! straight into the handler graph) and the SAME page chrome the composition root
//! boots ([`ferropress_serve::default_theme`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt; // for `oneshot`

use ferropress_core::hook::{HookDispatcher, HookEvent};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{
    Block, BlockKind, BlockTree, COMMENT_TYPE, InlineRun, POST_TYPE, REDIRECT_TYPE, Status,
    TAXONOMY_TYPE, TERM_TYPE, USER_TYPE,
};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_serve::{AuthorDirectory, AuthorsHandle, load_author_directory};
use ferropress_store_embedded::EmbeddedStore;

use crate::{AppState, path_is_front_or_archive_owned, router, strip_bare_page_one_suffix};

const PARAGRAPH_TEXT: &str = "Hello from the Ferropress end-to-end test.";
const PUBLISHED_SLUG: &str = "hello-world";
const DRAFT_SLUG: &str = "still-a-draft";

/// The block-tree JSON for a post whose body is one paragraph. Built via the
/// domain types + `to_json_value`, so it matches exactly what
/// `BlockTree::from_json_value` expects on read.
fn paragraph_block_tree_json() -> serde_json::Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000TEST".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: PARAGRAPH_TEXT.to_owned(),
                marks: Vec::new(),
                href: None,
            }],
        },
        children: Vec::new(),
    }]);
    tree.to_json_value().expect("block tree serializes to JSON")
}

/// Insert one Post with the given slug + status + a single-paragraph body. Only
/// the fields the serve path reads are populated. Returns the post's id (most callers
/// discard it; a few need it to link a term).
async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str, status: Status) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("Hello World".to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );

    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding a post must succeed")
}

/// Link a Post to a Term (the M:N `terms` edge) — the http-crate twin of
/// `ferropress-serve`'s own `link_term` test helper.
async fn link_term(store: &Arc<dyn RhypeStore>, post_id: ObjectId, term_id: ObjectId) {
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post_id,
        field: "terms".to_owned(),
    };
    store
        .link(&edge, term_id, HashMap::new())
        .await
        .expect("linking the post term must succeed");
}

/// Boot a real embedded store + the SAME theme the composition root uses, into an
/// `AppState`. Returns the store handle (for seeding) and the state (for serving).
/// A `PluginSettingsReader` that never has a stored value — used where a plugin
/// imports `fp_get_setting` (so the host function must be wired to instantiate) but
/// the test doesn't exercise configuration.
struct NullSettings;
impl ferropress_core::plugin_caps::PluginSettingsReader for NullSettings {
    fn get_setting(
        &self,
        _namespace: &str,
        _key: &str,
    ) -> ferropress_core::error::Result<Option<serde_json::Value>> {
        Ok(None)
    }
}

fn boot_state(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    // The EXACT chrome the server boots — not a test-local template.
    let theme = ferropress_serve::default_theme_handle().expect("default theme builds");
    let state = AppState::new(Arc::clone(&store), blobs, theme);
    (store, state)
}

/// Drive one GET through the real router and return (status, body string).
async fn get(state: &AppState, path: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("request builds");

    // `router(..)` is the EXACT graph `HttpServer::serve` runs; `oneshot` feeds
    // the request straight in, no TcpListener.
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");

    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    (
        status,
        String::from_utf8(bytes.to_vec()).expect("utf-8 body"),
    )
}

#[tokio::test]
async fn serves_published_post_end_to_end() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, PUBLISHED_SLUG, Status::Published).await;

    // A published post resolves and renders. Asserting the rendered paragraph
    // sits *inside* the chrome <body> proves store -> render -> theme -> http and
    // rules out the text leaking outside the document body.
    let (status, body) = get(&state, &format!("/{PUBLISHED_SLUG}")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "published post must be 200; body=\n{body}"
    );

    let rendered = format!("<p>{PARAGRAPH_TEXT}</p>");
    let body_open = body.find("<body>").expect("chrome must have <body>");
    let body_close = body.find("</body>").expect("chrome must have </body>");
    let para_at = body
        .find(&rendered)
        .expect("the rendered <p> paragraph must be present");
    assert!(
        body_open < para_at && para_at < body_close,
        "rendered paragraph must sit inside <body>; body was:\n{body}"
    );
    assert!(
        body.contains("<!doctype html>"),
        "must be wrapped in chrome; body was:\n{body}"
    );
}

#[tokio::test]
async fn an_unknown_slug_is_the_themed_not_found_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, PUBLISHED_SLUG, Status::Published).await;

    // An unknown slug is a 404 rendered as the theme's not-found page (see `error_pages`).
    let (status, body) = get(&state, "/no-such-slug").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown slug must be 404");
    assert!(
        body.contains(ferropress_serve::NOT_FOUND_TITLE),
        "a miss renders the not-found page; body was:\n{body}"
    );
}

#[tokio::test]
async fn the_health_probe_answers_ok() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    let (status, body) = get(&state, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "ok");
}

/// Once the regen loop is gone nothing keeps the site current: the probe fails, so the
/// instance is restarted rather than left serving pages that lag the store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_health_probe_fails_once_the_regen_loop_has_ended() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut site = live_site::boot_live(tmp.path()).await;
    assert_eq!(get(&site.state, "/healthz").await.0, StatusCode::OK);

    site.end_regen().await;
    let (status, body) = get(&site.state, "/healthz").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body, "regen loop ended");
}

#[tokio::test]
async fn draft_post_is_not_served() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, DRAFT_SLUG, Status::Draft).await;

    // The slug EXISTS but the post is a draft. A 404 here can only come from the
    // `is_published` status gate — not a routing or lookup miss — which proves the
    // gate actually runs.
    let (status, body) = get(&state, &format!("/{DRAFT_SLUG}")).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a draft must not be served; body=\n{body}"
    );
    assert!(
        body.contains(ferropress_serve::NOT_FOUND_TITLE) && !body.contains(PARAGRAPH_TEXT),
        "a draft answers the not-found page, never its own content; body=\n{body}"
    );
}

// --- Cross-entity byline resolution through the real HTTP read path ----------

/// Seed a `User` with a unique uuid + display name; return its id.
async fn seed_user(store: &Arc<dyn RhypeStore>, uuid: &str, display_name: &str) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(uuid.to_owned()));
    fields.insert(
        "display_name".to_owned(),
        Value::String(display_name.to_owned()),
    );
    store
        .create(&TypeName::from(USER_TYPE), fields)
        .await
        .expect("seeding a user must succeed")
}

/// Seed a published post whose `author` to-one relation is linked to `user_id`.
async fn seed_authored_post(store: &Arc<dyn RhypeStore>, slug: &str, user_id: ObjectId) {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("Hello World".to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    let post_id = store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding a post must succeed");
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post_id,
        field: "author".to_owned(),
    };
    store
        .link(&edge, user_id, HashMap::new())
        .await
        .expect("linking the post author must succeed");
}

/// The full HTTP read path (`router -> serve_page -> serve_path -> compose`) resolves a
/// post's byline LIVE from the shared author directory: renaming the author — as the
/// regen loop does on a `User` change, swapping the SAME `AuthorsHandle` `AppState`
/// holds — updates the byline on the ALREADY-CACHED page with NO regeneration.
#[tokio::test]
async fn serve_page_resolves_byline_live_from_the_author_directory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());

    let user_id = seed_user(&store, "user-ada", "Ada Lovelace").await;
    seed_authored_post(&store, PUBLISHED_SLUG, user_id).await;

    // Wire the live author directory into the state exactly as the composition root does.
    let authors = AuthorsHandle::new(load_author_directory(&store).await.unwrap());
    let state = state.with_authors(authors.clone());

    // First GET (a cache MISS): the byline renders the author's current name.
    let (status, body) = get(&state, &format!("/{PUBLISHED_SLUG}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("By Ada Lovelace"),
        "the byline must render the author's name; was:\n{body}"
    );

    // Rename the author by swapping the shared handle (what the regen loop does on a
    // `User` change off the feed). No page cache is touched.
    authors.set(AuthorDirectory::from_pairs([(
        user_id.0,
        "Ada, Countess of Lovelace".to_owned(),
    )]));

    // Second GET: a cache HIT, yet the byline reflects the NEW name — composed live.
    let (status2, body2) = get(&state, &format!("/{PUBLISHED_SLUG}")).await;
    assert_eq!(status2, StatusCode::OK);
    assert!(
        body2.contains("By Ada, Countess of Lovelace"),
        "the renamed byline must show live on the cached page; was:\n{body2}"
    );
    assert!(
        !body2.contains("By Ada Lovelace"),
        "the stale byline must be gone; was:\n{body2}"
    );
}

mod archives;
mod comment_moderation;
mod date_archives;
mod error_pages;
mod feeds;
pub(crate) mod live_site;
mod media_aliases;
mod media_serving;
mod non_ascii_paths;
mod plugins;
mod publish_flow;
mod redirect_admin;
mod redirect_mcp;
mod redirects;
mod render_budget;
mod scheduled_publish;
mod seo;
mod serve_loop;
mod term_archive_urls;
mod term_redirects;
mod theme_assets;
mod trash_flow;
