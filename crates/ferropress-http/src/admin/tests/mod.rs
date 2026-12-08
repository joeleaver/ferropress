//! Admin API integration tests — drive the EXACT [`router`](crate::router) the
//! server serves, against a REAL embedded store, via `tower`'s `oneshot` (no
//! socket). They cover the full authenticated round-trip (login → cookie → me →
//! list → get → save → re-read), the auth gate (no/invalid session → 401), the
//! capability gate (a low-role session → 403), and save validation.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt; // for `oneshot`

use ferropress_auth::SigningKey;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{
    Block, BlockKind, BlockTree, Edge, InlineRun, MEDIA_TYPE, PAGE_TYPE, POST_TYPE, REDIRECT_TYPE,
    SETTING_TYPE, Status, USER_TYPE, WIDGET_TYPE,
};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_store_embedded::EmbeddedStore;

use crate::admin::AdminConfig;
use crate::{AppState, router};

/// Bug #5: slug-from-title derivation and field-attributed errors.
mod slug_and_fields;

/// Media: upload, serving, and the library (list, detail + usage, alt edit, delete).
mod media;

/// The media library: paged list, detail + usage, alt edit, delete.
mod media_library;

/// Upload size limits: over axum's 2 MiB default accepted; over the cap a JSON error.
mod upload_limits;

/// Media held as plain data (site setting, plugin setting, widget) blocks delete.
mod media_in_use;

/// Login, logout, the session gate (401) and the capability gate (403).
mod auth;

/// The session through the real extractor: revocation (demotion, deletion, logout,
/// password change), token validity, `Cookie` parsing, and the cookie set.
mod session;

/// Users (Administrator-only): create, role change, password reset, delete, guards.
mod users;

/// Your own profile: display name and password.
mod profile;

// API tokens: mint / list / revoke, and bearer authentication.
mod api_tokens;
/// Theme editing's gate (`ManageThemes`, by session or token alike) and the audit trail
/// naming each change's author and token.
mod theme_access;

/// Posts: list/get/save round-trip, featured media, create, and save/create validation.
mod posts;

/// The publish date: stamped on first publish, kept after, and what public listings order by.
mod publish_date;

/// The editable publish date: backdating, scheduling, validation and its role gate.
mod publish_date_edit;

/// Per-author ownership scoping (EditOwnContent / Publish* gating / author backfill).
mod role_scoping;

/// Site settings (GET/PUT /admin/api/settings — ManageSettings).
mod settings;

/// Theme options (GET/PUT /admin/api/appearance/settings and /admin/api/themes/{id}/settings).
pub(crate) mod theme_settings;

/// Draft preview (GET /admin/preview/{id}) — WordPress-style new-tab preview.
mod preview;

/// Plugin config (GET /admin/api/plugins, GET/PUT /admin/api/plugins/{id}/settings
/// — ManagePlugins). Uses a fake PluginCatalog so the tests need no built wasm.
pub(crate) mod plugin_config;

/// Pages: hierarchy, cascade + redirects, cross-entity uniqueness, preview.
mod pages;

/// Nav menus: CRUD + whole-tree reconcile, guards, link candidates, resolved sidecar.
mod menus;

/// Nav menus: the auto-add-new-pages hook (Increment 4, F3).
mod menu_auto_add;

/// Nav menus: the whole-tree save's required `rev` (missing → 400, stale → 409, nothing written).
mod menu_rev;

/// Taxonomy terms: CRUD + hierarchy, write gates, listing (counts, `q`, limit), stale-rev guard.
mod terms;

/// Taxonomy terms on posts: save-time reconcile, validation, inline new tags.
mod term_assignment;

/// Taxonomy archive paths: reserved slugs, page/archive path collisions, and the
/// redirect shadow-guard's write-time touch point (Slice D1).
mod term_paths;

/// `reconcile_to_one`, the shared to-one link idiom, against the real store.
mod reconcile;

/// Comment moderation: gates, the status-filtered list, actions, trash-only delete.
mod comments;

/// Widgets (split write contract, Increment 1 backend, S4): CRUD, capability gate,
/// stale-rev guard, unknown-kind rows, and create/update input hygiene.
mod widgets;

/// Widgets: the order PUT (validation, concurrent adds, cross-area and inactive moves).
mod widget_order;

/// Widgets: config documents (custom-HTML size + sanitizing, schema defaults,
/// replace-not-merge) and the composite GET's `refs`.
mod widget_config;

/// Redirect origins: content can't take an administrator's redirect's path, and still
/// retires an automatic one.
mod redirect_origin;
/// Redirect paths: the one escaped form they are written in, through every write and read,
/// and rows stored before it.
mod redirect_paths;
/// Redirects: Administrator-only CRUD, every validation rule's status and field, and the
/// automatic moved-page rows.
mod redirects;
/// Theme editing: who may, and edit → validate → publish → history → diff → revert.
pub(crate) mod themes_api;
/// Binary theme assets: upload, publish and serve an image and a font; the refusals.
mod themes_api_assets;
/// Theme editing's three-way read of each conflicted file.
mod themes_api_conflict_sides;
/// Theme editing's refusals: stale drafts, a pending deploy, the gate, bad values.
mod themes_api_conflicts;
/// Theme editing's export download: the patch, its headers, and its refusals.
mod themes_api_export;
/// A reverted deploy ("older" files) and the default target of a rebase with none given.
pub(crate) mod themes_api_redeploy;
/// Themes as zip archives: import one as a store-owned theme, export one, the refusals.
pub(crate) mod themes_api_zip;
/// The theme preview: its page, tokens, frame sandbox and refusals.
mod themes_preview;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

const SECRET: &str = "test-admin-signing-secret";
const TTL_MS: i64 = 60 * 60 * 1000; // 1h

pub(crate) fn boot(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    let admin = AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret(SECRET)),
        bundle_dir: None, // API tested without a built wasm bundle
        cookie_secure: false,
        session_ttl_ms: TTL_MS,
    };
    let state = AppState::new(Arc::clone(&store), blobs, theme).with_admin(admin);
    (store, state)
}

pub(crate) fn one_paragraph(text: &str) -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000TEST".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
            }],
        },
        children: Vec::new(),
    }])
    .to_json_value()
    .expect("tree json")
}

/// Seed a user with a known password + role. Returns the new id.
pub(crate) async fn seed_user(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    password: &str,
    role: &str,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert(
        "email".to_owned(),
        Value::String(format!("{slug}@example.test")),
    );
    f.insert("uuid".to_owned(), Value::String(format!("uuid-{slug}")));
    f.insert(
        "display_name".to_owned(),
        Value::String(format!("User {slug}")),
    );
    f.insert("role".to_owned(), Value::String(role.to_owned()));
    f.insert(
        "password_hash".to_owned(),
        Value::String(crate::test_hash::seeded_hash(password)),
    );
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    store
        .create(&TypeName::from(USER_TYPE), f)
        .await
        .expect("seed user")
}

/// Seed a post. Returns the new id.
async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str, status: Status) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("title".to_owned(), Value::String(format!("Title {slug}")));
    f.insert("post_type".to_owned(), Value::String("post".to_owned()));
    f.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    f.insert(
        "block_tree".to_owned(),
        Value::Json(one_paragraph("original body")),
    );
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    store
        .create(&TypeName::from(POST_TYPE), f)
        .await
        .expect("seed post")
}

/// Seed a `Media` row (mirrors the scalar fields the upload handler writes, minus
/// the `meta` Json field this test doesn't read) so a test can feature it. Returns
/// the created row's `ObjectId` (`uuid` is an input, echoed in the served URL).
async fn seed_media(store: &Arc<dyn RhypeStore>, uuid: &str) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("uuid".to_owned(), Value::String(uuid.to_owned()));
    f.insert("slug".to_owned(), Value::String(uuid.to_owned()));
    f.insert("filename".to_owned(), Value::String(format!("{uuid}.png")));
    f.insert(
        "mime_type".to_owned(),
        Value::String("image/png".to_owned()),
    );
    f.insert("byte_size".to_owned(), Value::U64(68));
    f.insert("width".to_owned(), Value::U32(1));
    f.insert("height".to_owned(), Value::U32(1));
    f.insert("alt_text".to_owned(), Value::String(String::new()));
    f.insert("caption".to_owned(), Value::String(String::new()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert(
        "blob_key".to_owned(),
        Value::String(format!("media/{uuid}.png")),
    );
    f.insert("plaintext".to_owned(), Value::String(String::new()));
    f.insert("focal_x".to_owned(), Value::F32(0.5));
    f.insert("focal_y".to_owned(), Value::F32(0.5));
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    store
        .create(&TypeName::from(MEDIA_TYPE), f)
        .await
        .expect("seed media")
}

/// POST /admin/api/posts (create) with the given cookie + JSON body; return
/// (status, body json).
async fn do_create(
    state: &AppState,
    cookie: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/posts")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// A generic authenticated JSON request against the real router → (status, body json).
/// `body: None` sends an empty body (for GET/DELETE).
async fn do_json(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let req = match body {
        Some(j) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(j.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// Count a menu detail's items that target the given Page id (via GET /menus/{id}).
async fn page_items_in_menu(
    state: &AppState,
    cookie: &str,
    menu_id: u64,
    page_id: u64,
) -> (bool, usize) {
    let (_, detail) = do_json(
        state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        cookie,
        None,
    )
    .await;
    let auto = detail["auto_add_pages"].as_bool().unwrap_or(false);
    let n = detail["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|it| {
                    it["target"]["kind"] == "page"
                        && it["target"]["id"] == serde_json::json!(page_id)
                })
                .count()
        })
        .unwrap_or(0);
    (auto, n)
}

/// POST /admin/api/login and return (status, set-cookie value, body json).
pub(crate) async fn do_login(
    state: &AppState,
    username: &str,
    password: &str,
) -> (StatusCode, Option<String>, serde_json::Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "username": username, "password": password }).to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());
    let body = to_json(resp).await;
    (status, cookie, body)
}

/// The `fp_session=…` name=value pair (first segment) from a Set-Cookie header, to
/// send back as a `Cookie` request header.
fn session_pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_owned()
}

async fn to_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
    }
}

// ---------------------------------------------------------------------------
// Shared: posts by author (role scoping, preview, taxonomies)
// ---------------------------------------------------------------------------

/// Link `user_id` as the `author` of `post_id`. Posts made by `seed_post` are born
/// null-author (like a CLI-seeded row); give one an author to exercise ownership.
async fn set_author(store: &Arc<dyn RhypeStore>, post_id: ObjectId, user_id: ObjectId) {
    store
        .link(
            &Edge {
                type_name: TypeName::from(POST_TYPE),
                id: post_id,
                field: "author".to_owned(),
            },
            user_id,
            FieldMap::new(),
        )
        .await
        .expect("link author");
}

/// GET /admin/api/posts/{id} → (status, body).
async fn do_get(state: &AppState, cookie: &str, id: u64) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri(format!("/admin/api/posts/{id}"))
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

// ---------------------------------------------------------------------------
// Shared: an administrator session cookie (plugins, pages, menus, taxonomies, media)
// ---------------------------------------------------------------------------

pub(crate) async fn admin_cookie(state: &AppState, store: &Arc<dyn RhypeStore>) -> String {
    seed_user(store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(state, "jane", "hunter2hunter2").await;
    session_pair(&cookie.unwrap())
}

// ---------------------------------------------------------------------------
// Shared: plugin settings (plugin config, media in use)
// ---------------------------------------------------------------------------

async fn do_put_plugin_settings(
    state: &AppState,
    id: &str,
    cookie: &str,
    values: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/plugins/{id}/settings"))
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "values": values }).to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

// ---------------------------------------------------------------------------
// Shared: pages (pages, menus, taxonomies, media)
// ---------------------------------------------------------------------------

/// Drive one admin request (optional JSON body) with a cookie; return (status, body json).
async fn req(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let body = match body {
        Some(j) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(j.to_string())
        }
        None => Body::empty(),
    };
    let resp = router(state.clone())
        .oneshot(b.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// Create a page via the API; return its id (panics on non-200 with the body).
async fn create_page(
    state: &AppState,
    cookie: &str,
    slug: &str,
    parent: Option<u64>,
    status: &str,
) -> u64 {
    let (code, body) = req(
        state,
        "POST",
        "/admin/api/pages",
        cookie,
        Some(serde_json::json!({
            "title": format!("Page {slug}"),
            "slug": slug,
            "status": status,
            "block_tree": one_paragraph("body"),
            "parent": parent,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "create page {slug}: {body}");
    body["id"].as_u64().expect("create returns an id")
}

/// The stored `path` scalar of a page.
async fn page_path(store: &Arc<dyn RhypeStore>, id: u64) -> String {
    match store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(id))
        .await
        .expect("get page")
        .get("path")
    {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// All `(from_path, to_path)` redirect rows in the store.
async fn all_redirects(store: &Arc<dyn RhypeStore>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = store
        .scan(&TypeName::from(REDIRECT_TYPE))
        .await
        .expect("scan redirects")
        .iter()
        .filter_map(|o| {
            let from = match o.get("from_path") {
                Some(Value::String(s)) => s.clone(),
                _ => return None,
            };
            let to = match o.get("to_path") {
                Some(Value::String(s)) => s.clone(),
                _ => return None,
            };
            Some((from, to))
        })
        .collect();
    out.sort();
    out
}

// ---------------------------------------------------------------------------
// Shared: nav menus
// ---------------------------------------------------------------------------

/// Issue an authed admin request with an optional JSON body; return (status, json).
pub(crate) async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let body = match body {
        Some(j) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(j.to_string())
        }
        None => Body::empty(),
    };
    let resp = router(state.clone())
        .oneshot(b.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

// ---------------------------------------------------------------------------
// Shared: taxonomies + terms
// ---------------------------------------------------------------------------

/// Seed a taxonomy row (the migrate tool's shape). Returns the new id.
pub(crate) async fn seed_taxonomy(
    store: &Arc<dyn RhypeStore>,
    key: &str,
    hierarchical: bool,
    multiple: bool,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("key".to_owned(), Value::String(key.to_owned()));
    f.insert("label".to_owned(), Value::String(key.to_owned()));
    f.insert("hierarchical".to_owned(), Value::Bool(hierarchical));
    f.insert("multiple".to_owned(), Value::Bool(multiple));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    store
        .create(&TypeName::from("Taxonomy"), f)
        .await
        .expect("seed taxonomy")
}

/// Seed a Term row DIRECTLY (bypassing the admin handlers' own validation) linked
/// to `taxonomy_id` and, optionally, a parent term — for tests that need term
/// fixtures without exercising `create`'s own guards. `meta` starts empty (rev 0
/// — a genuinely never-touched term, matching what a migrate-tool-seeded row
/// looks like before its first admin edit).
pub(crate) async fn seed_term(
    store: &Arc<dyn RhypeStore>,
    taxonomy_id: ObjectId,
    slug: &str,
    name: &str,
    parent: Option<ObjectId>,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = store
        .create(&TypeName::from("Term"), f)
        .await
        .expect("seed term");
    store
        .link(
            &Edge {
                type_name: TypeName::from("Term"),
                id,
                field: "taxonomy".to_owned(),
            },
            taxonomy_id,
            HashMap::new(),
        )
        .await
        .expect("link term taxonomy");
    if let Some(p) = parent {
        store
            .link(
                &Edge {
                    type_name: TypeName::from("Term"),
                    id,
                    field: "parent".to_owned(),
                },
                p,
                HashMap::new(),
            )
            .await
            .expect("link term parent");
    }
    id
}

/// Log a seeded user in and return the ready-to-send `Cookie` header value.
pub(crate) async fn login_cookie(state: &AppState, slug: &str) -> String {
    let (status, cookie, body) = do_login(state, slug, "hunter2hunter2").await;
    assert_eq!(status, StatusCode::OK, "login body: {body}");
    session_pair(&cookie.expect("login sets a cookie"))
}

/// A full, valid post-save body (the PUT requires every scalar); `extra` merges
/// additional keys (e.g. `terms` / `new_terms`) on top.
fn post_save_body(slug: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut body = serde_json::json!({
        "title": format!("Title {slug}"),
        "slug": slug,
        "status": "draft",
        "block_tree": one_paragraph("body"),
    });
    if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    body
}

// ---------------------------------------------------------------------------
// Shared: widgets
// ---------------------------------------------------------------------------

/// `POST /admin/api/widgets` through the real API.
async fn create_widget(
    state: &AppState,
    cookie: &str,
    area: &str,
    kind: &str,
    title: Option<&str>,
    config: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut body = serde_json::json!({ "area": area, "kind": kind });
    if let Some(t) = title {
        body["title"] = serde_json::json!(t);
    }
    if let Some(c) = config {
        body["config"] = c;
    }
    do_json(state, "POST", "/admin/api/widgets", cookie, Some(body)).await
}
