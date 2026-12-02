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

use ferropress_auth::{SigningKey, hash_password};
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

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

const SECRET: &str = "test-admin-signing-secret";
const TTL_MS: i64 = 60 * 60 * 1000; // 1h

fn boot(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open(dir.join("db")).expect("open store"));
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

fn one_paragraph(text: &str) -> serde_json::Value {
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

/// A valid 1×1 PNG (the smallest real image `imagesize` can sniff a type + size
/// from). Decoded from base64 so the fixture stays readable.
fn tiny_png() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==",
        )
        .expect("valid base64 PNG")
}

/// A minimal PNG *header* declaring `width`×`height`. `imagesize` reads dimensions
/// from the IHDR at fixed offsets and needs no IDAT/IEND, so this is enough to test
/// the dimension guard with a tiny file that CLAIMS a huge canvas.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut v = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]; // PNG signature
    v.extend_from_slice(&[0, 0, 0, 0x0D]); // IHDR chunk length = 13
    v.extend_from_slice(b"IHDR");
    v.extend_from_slice(&width.to_be_bytes());
    v.extend_from_slice(&height.to_be_bytes());
    v.extend_from_slice(&[8, 2, 0, 0, 0]); // bit depth, color type, compression, filter, interlace
    v
}

/// Build a `multipart/form-data` body with a `file` part (bytes + filename + a
/// declared content-type — which the server IGNORES in favor of sniffing) and an
/// `alt` text part. Returns the `Content-Type` header value + the raw body bytes.
fn multipart_image(
    filename: &str,
    declared_ct: &str,
    bytes: &[u8],
    alt: &str,
) -> (String, Vec<u8>) {
    let boundary = "FerropressTestBoundary8f3a";
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(format!("Content-Type: {declared_ct}\r\n\r\n").as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"alt\"\r\n\r\n");
    body.extend_from_slice(alt.as_bytes());
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// Seed a user with a known password + role. Returns the new id.
async fn seed_user(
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
        Value::String(hash_password(password).expect("hash")),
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

/// Link a media row's `uploaded_by` to a user (mirrors the upload handler's edge), so
/// a test can exercise the media library's authorship scoping.
async fn link_uploader(store: &Arc<dyn RhypeStore>, media_id: ObjectId, user_id: ObjectId) {
    let edge = Edge {
        type_name: TypeName::from(MEDIA_TYPE),
        id: media_id,
        field: "uploaded_by".to_owned(),
    };
    store
        .link(&edge, user_id, FieldMap::new())
        .await
        .expect("link uploaded_by");
}

/// GET /admin/api/media with a cookie; return (status, body json).
async fn do_media_list(state: &AppState, cookie: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("GET")
        .uri("/admin/api/media")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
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
async fn do_login(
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
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn login_then_me_roundtrips_with_the_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;

    let (status, cookie, body) = do_login(&state, "jane", "hunter2hunter2").await;
    assert_eq!(status, StatusCode::OK, "login body: {body}");
    let cookie = cookie.expect("login sets a cookie");
    assert!(cookie.contains("fp_session="), "cookie: {cookie}");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert!(
        !cookie.contains("Secure"),
        "cookie_secure=false omits Secure"
    );
    assert_eq!(body["user"]["username"], "jane");
    assert_eq!(body["user"]["role"], "administrator");

    // GET /admin/api/me with the cookie returns the same user.
    let req = Request::builder()
        .uri("/admin/api/me")
        .header(header::COOKIE, session_pair(&cookie))
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let me = to_json(resp).await;
    assert_eq!(me["user"]["username"], "jane");
}

#[tokio::test]
async fn login_is_uniform_401_for_bad_password_and_unknown_user() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;

    let (bad_pw, _, _) = do_login(&state, "jane", "wrong").await;
    assert_eq!(bad_pw, StatusCode::UNAUTHORIZED);

    let (unknown, cookie, _) = do_login(&state, "nobody", "whatever").await;
    assert_eq!(unknown, StatusCode::UNAUTHORIZED);
    assert!(
        cookie.is_none(),
        "a failed login must not set a session cookie"
    );
}

#[tokio::test]
async fn guarded_routes_reject_without_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    for (method, uri) in [
        ("GET", "/admin/api/posts"),
        ("GET", "/admin/api/me"),
        ("GET", "/admin/api/posts/1"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let resp = router(state.clone()).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
    }

    // A forged/garbage cookie is also rejected.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, "fp_session=not.a.valid.token")
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn low_role_session_is_forbidden_from_posts() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    // A subscriber authenticates fine but lacks EditOthersContent.
    seed_user(&store, "sam", "passwordpassword", "subscriber").await;

    let (status, cookie, _) = do_login(&state, "sam", "passwordpassword").await;
    assert_eq!(status, StatusCode::OK);
    let cookie = session_pair(&cookie.unwrap());

    // me works (valid session)...
    let req = Request::builder()
        .uri("/admin/api/me")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );

    // ...but listing posts is forbidden.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn list_get_save_roundtrip_updates_body_and_plaintext() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post_id = seed_post(&store, "hello-world", Status::Published).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // List includes the seeded post.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let posts = to_json(resp).await;
    let arr = posts.as_array().expect("array");
    assert!(
        arr.iter()
            .any(|p| p["id"] == post_id.0 && p["slug"] == "hello-world"),
        "list must contain the seeded post: {posts}"
    );

    // Get the post's body.
    let req = Request::builder()
        .uri(format!("/admin/api/posts/{}", post_id.0))
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = to_json(resp).await;
    assert_eq!(detail["status"], "published");
    assert!(detail["block_tree"]["blocks"].is_array());

    // Save an edited body.
    let new_tree = one_paragraph("a freshly edited body about ferrous metallurgy");
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{}", post_id.0))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({
                "title": "Hello, edited",
                "slug": "hello-world",
                "status": "published",
                "block_tree": new_tree,
            })
            .to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "save should succeed");
    let saved = to_json(resp).await;
    assert!(saved["updated_at"].as_i64().unwrap() > 0);

    // Re-read directly from the store: body, title, plaintext, updated_at all updated.
    let obj = store
        .get(&TypeName::from(POST_TYPE), post_id)
        .await
        .expect("get");
    assert!(matches!(obj.get("title"), Some(Value::String(s)) if s == "Hello, edited"));
    let stored_tree = match obj.get("block_tree") {
        Some(Value::Json(j)) => j.clone(),
        other => panic!("block_tree must be Json, got {other:?}"),
    };
    assert_eq!(stored_tree, new_tree, "the edited body must be persisted");
    // plaintext is re-derived from the new body (feeds @vectorize search).
    assert!(
        matches!(obj.get("plaintext"), Some(Value::String(s)) if s.contains("ferrous metallurgy")),
        "plaintext must be re-derived on save: {:?}",
        obj.get("plaintext")
    );
    assert!(matches!(obj.get("updated_at"), Some(Value::DateTime(_))));
}

#[tokio::test]
async fn featured_media_set_read_and_cleared() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post_id = seed_post(&store, "featured", Status::Published).await;
    let uuid = "0191aaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let media_id = seed_media(&store, uuid).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let save_body = |featured: serde_json::Value| {
        serde_json::json!({
            "title": "Featured",
            "slug": "featured",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "featured_media": featured,
        })
        .to_string()
    };
    let put = |body: String| {
        Request::builder()
            .method("PUT")
            .uri(format!("/admin/api/posts/{}", post_id.0))
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let get = || {
        Request::builder()
            .uri(format!("/admin/api/posts/{}", post_id.0))
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap()
    };

    // Save WITH a featured image → get_one returns {id, url} keyed by the uuid.
    let resp = router(state.clone())
        .oneshot(put(save_body(serde_json::json!(media_id.0))))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "save with featured should succeed"
    );
    let detail = to_json(router(state.clone()).oneshot(get()).await.unwrap()).await;
    assert_eq!(detail["featured_media"]["id"], media_id.0);
    assert_eq!(detail["featured_media"]["url"], format!("/media/{uuid}"));

    // The list row carries the same thumbnail URL.
    let list = to_json(
        router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/admin/api/posts")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(
        list.as_array().unwrap().iter().any(|p| p["id"] == post_id.0
            && p["featured_media"]["url"] == format!("/media/{uuid}")),
        "list row must carry featured_media: {list}"
    );

    // Save with null clears the relation.
    let resp = router(state.clone())
        .oneshot(put(save_body(serde_json::Value::Null)))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = to_json(router(state.clone()).oneshot(get()).await.unwrap()).await;
    assert!(
        detail["featured_media"].is_null(),
        "featured should be cleared: {detail}"
    );

    // A nonexistent featured id is rejected up front (no half-save).
    let resp = router(state.clone())
        .oneshot(put(save_body(serde_json::json!(9_999_999))))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::BAD_REQUEST,
        "a bogus featured_media id must 400"
    );
}

#[tokio::test]
async fn create_with_featured_then_replace_keeps_it_to_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let a = seed_media(&store, "0191aaaa-0000-7000-8000-000000000001").await;
    let b = seed_media(&store, "0191bbbb-0000-7000-8000-000000000002").await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // Create a post WITH a featured image (the create path + its link).
    let (status, body) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "New", "slug": "new-featured",
            "block_tree": one_paragraph("body"), "featured_media": a.0,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create body: {body}");
    let post_id = body["id"].as_u64().expect("new id");

    let get = |cookie: &str| {
        Request::builder()
            .uri(format!("/admin/api/posts/{post_id}"))
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap()
    };
    let detail = to_json(router(state.clone()).oneshot(get(&cookie)).await.unwrap()).await;
    assert_eq!(detail["featured_media"]["id"], a.0, "create must attach A");

    // Replace A -> B on save.
    let resp = router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/admin/api/posts/{post_id}"))
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "title": "New", "slug": "new-featured", "status": "draft",
                        "block_tree": one_paragraph("body"), "featured_media": b.0,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = to_json(router(state.clone()).oneshot(get(&cookie)).await.unwrap()).await;
    assert_eq!(
        detail["featured_media"]["id"], b.0,
        "A must be replaced by B"
    );

    // The to-one invariant: exactly ONE featured link remains (no A+B accumulation).
    let links = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post_id),
            field: "featured_media".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(links.len(), 1, "exactly one featured link");
    assert_eq!(links[0].0, b, "the single link is B");

    // Create with a nonexistent featured id is rejected (create's up-front guard).
    let (status, _) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "Bad", "slug": "bad-featured",
            "block_tree": one_paragraph("x"), "featured_media": 9_999_999,
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "bogus featured id must 400 on create"
    );
}

#[tokio::test]
async fn save_rejects_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post_id = seed_post(&store, "hello", Status::Published).await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let put = |body: serde_json::Value| {
        let cookie = cookie.clone();
        let state = state.clone();
        async move {
            let req = Request::builder()
                .method("PUT")
                .uri(format!("/admin/api/posts/{}", post_id.0))
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            router(state).oneshot(req).await.unwrap().status()
        }
    };
    let good_tree = one_paragraph("x");

    // Empty slug with no slug-worthy title to derive one from.
    assert_eq!(
        put(
            serde_json::json!({"title":"!!","slug":"  ","status":"published","block_tree":good_tree})
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    // Unknown status.
    assert_eq!(
        put(serde_json::json!({"title":"t","slug":"hello","status":"nonsense","block_tree":good_tree}))
            .await,
        StatusCode::BAD_REQUEST
    );
    // Malformed block tree.
    assert_eq!(
        put(serde_json::json!({"title":"t","slug":"hello","status":"published","block_tree":{"nope":1}}))
            .await,
        StatusCode::BAD_REQUEST
    );
    // Illegal transition: published -> scheduled is not allowed.
    assert_eq!(
        put(serde_json::json!({"title":"t","slug":"hello","status":"scheduled","block_tree":good_tree}))
            .await,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn save_rejects_a_slug_taken_by_another_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let a = seed_post(&store, "iron-oxide", Status::Published).await;
    let b = seed_post(&store, "hello", Status::Published).await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());
    let tree = one_paragraph("body");

    // Saving post B with A's slug is a 409 conflict (would make one unreachable).
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{}", b.0))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"title":"t","slug":"iron-oxide","status":"published","block_tree":tree})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::CONFLICT
    );

    // But saving post A with its OWN slug is fine (self is not a clash).
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{}", a.0))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"title":"t","slug":"iron-oxide","status":"published","block_tree":tree})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn create_stamps_a_full_post_and_attributes_the_author() {
    use ferropress_core::query::Edge;

    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // Create a blank draft (no status → defaults to Draft).
    let (status, body) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "A new dispatch",
            "slug": "a-new-dispatch",
            "block_tree": one_paragraph("first words on the sheet"),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create body: {body}");
    let new_id = body["id"].as_u64().expect("create returns an id");
    assert!(body["created_at"].as_i64().unwrap() > 0);

    // The post is readable, is a Draft, and carries the derived + stamped fields.
    let obj = store
        .get(&TypeName::from(POST_TYPE), ObjectId(new_id))
        .await
        .expect("get created");
    assert!(matches!(obj.get("title"), Some(Value::String(s)) if s == "A new dispatch"));
    assert!(matches!(obj.get("slug"), Some(Value::String(s)) if s == "a-new-dispatch"));
    assert!(matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Draft.as_str()));
    assert!(matches!(obj.get("post_type"), Some(Value::String(s)) if s == "post"));
    assert!(
        matches!(obj.get("uuid"), Some(Value::String(s)) if !s.is_empty()),
        "a fresh uuid must be stamped: {:?}",
        obj.get("uuid")
    );
    assert!(
        matches!(obj.get("plaintext"), Some(Value::String(s)) if s.contains("first words")),
        "plaintext must be derived on create: {:?}",
        obj.get("plaintext")
    );
    assert!(matches!(obj.get("created_at"), Some(Value::DateTime(_))));
    assert!(matches!(obj.get("updated_at"), Some(Value::DateTime(_))));

    // The post is attributed to its creator via the `author` relation.
    let links = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(new_id),
            field: "author".to_owned(),
        })
        .await
        .expect("get author links");
    assert!(
        links.iter().any(|(id, _)| *id == jane),
        "the new post must be linked to its author {jane:?}: {links:?}"
    );

    // It shows up in the galley list.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let listed = to_json(router(state).oneshot(req).await.unwrap()).await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == new_id && p["slug"] == "a-new-dispatch"),
        "list must contain the created post: {listed}"
    );
}

#[tokio::test]
async fn create_accepts_an_explicit_publishable_status() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, body) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "Straight to press",
            "slug": "straight-to-press",
            "status": "published",
            "block_tree": one_paragraph("body"),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create body: {body}");
    let obj = store
        .get(
            &TypeName::from(POST_TYPE),
            ObjectId(body["id"].as_u64().unwrap()),
        )
        .await
        .expect("get");
    assert!(matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Published.as_str()));
}

#[tokio::test]
async fn create_rejects_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    seed_post(&store, "taken-slug", Status::Published).await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());
    let good_tree = one_paragraph("x");

    // Empty slug with no slug-worthy title to derive one from.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"!!","slug":"  ","block_tree":good_tree})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // A slug another post already holds is a conflict.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"taken-slug","block_tree":good_tree})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    // Unknown status.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"ok","status":"nonsense","block_tree":good_tree})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // A status that isn't a legal birth state (private/trashed are not reachable
    // directly from a fresh draft).
    for bad in ["private", "trashed"] {
        assert_eq!(
            do_create(
                &state,
                &cookie,
                serde_json::json!({"title":"t","slug":"ok","status":bad,"block_tree":good_tree})
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "status {bad:?} must be rejected at create"
        );
    }
    // Malformed block tree.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"ok","block_tree":{"nope":1}})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn create_requires_a_session_and_the_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "sam", "passwordpassword", "subscriber").await;
    let tree = one_paragraph("x");

    // No session → 401.
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/posts")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"title":"t","slug":"nope","block_tree":tree}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Authenticated but under-privileged → 403.
    let (_, cookie, _) = do_login(&state, "sam", "passwordpassword").await;
    let cookie = session_pair(&cookie.unwrap());
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"nope","block_tree":one_paragraph("x")})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn media_upload_then_serve_roundtrips() {
    use ferropress_core::query::Edge;

    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let png = tiny_png();
    let (ct, body) = multipart_image("Red Pixel.png", "image/png", &png, "a red pixel");
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "upload should succeed");
    let up = to_json(resp).await;
    let id = up["id"].as_u64().expect("upload returns an id");
    let url = up["url"].as_str().expect("upload returns a url").to_owned();
    assert!(url.starts_with("/media/"), "url is the served path: {url}");
    assert_eq!(up["mime_type"], "image/png");
    assert_eq!(up["width"], 1);
    assert_eq!(up["height"], 1);

    // The Media row carries the sniffed metadata (not the client's claims).
    let obj = store
        .get(&TypeName::from(MEDIA_TYPE), ObjectId(id))
        .await
        .expect("get media");
    assert!(matches!(obj.get("mime_type"), Some(Value::String(s)) if s == "image/png"));
    assert!(matches!(obj.get("byte_size"), Some(Value::U64(n)) if *n == png.len() as u64));
    assert!(matches!(obj.get("width"), Some(Value::U32(1))));
    assert!(matches!(obj.get("alt_text"), Some(Value::String(s)) if s == "a red pixel"));
    assert!(
        matches!(obj.get("slug"), Some(Value::String(s)) if s == "red-pixel"),
        "slug is derived from the filename stem: {:?}",
        obj.get("slug")
    );
    // The public URL is keyed by the unguessable uuid, NOT the sequential object id.
    let uuid = match obj.get("uuid") {
        Some(Value::String(s)) => s.clone(),
        other => panic!("media uuid must be a string, got {other:?}"),
    };
    assert_eq!(url, format!("/media/{uuid}"), "url is keyed by the uuid");
    assert_ne!(
        url,
        format!("/media/{id}"),
        "url must NOT be the sequential id"
    );

    // Attributed to its uploader via the `uploaded_by` relation.
    let links = store
        .get_links(&Edge {
            type_name: TypeName::from(MEDIA_TYPE),
            id: ObjectId(id),
            field: "uploaded_by".to_owned(),
        })
        .await
        .expect("get uploader links");
    assert!(
        links.iter().any(|(uid, _)| *uid == jane),
        "media must be attributed to its uploader {jane:?}: {links:?}"
    );

    // GET /media/{uuid} is PUBLIC (no cookie) and returns the exact bytes + content-type.
    let req = Request::builder().uri(&url).body(Body::empty()).unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap(),
        "image/png"
    );
    let served = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    assert_eq!(
        served.as_ref(),
        png.as_slice(),
        "served bytes must equal the uploaded bytes"
    );
}

#[tokio::test]
async fn media_upload_rejects_a_non_image() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // Bytes that are NOT an image, even though the part CLAIMS image/png — the server
    // sniffs the bytes and rejects.
    let (ct, body) = multipart_image(
        "evil.png",
        "image/png",
        b"<script>definitely not an image</script>",
        "",
    );
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::BAD_REQUEST,
        "content-type is not trusted; a non-image is rejected"
    );
}

#[tokio::test]
async fn media_upload_requires_a_session_and_the_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    // A subscriber authenticates fine but lacks UploadMedia (Author+).
    seed_user(&store, "sam", "passwordpassword", "subscriber").await;
    let png = tiny_png();

    // No session → 401.
    let (ct, body) = multipart_image("p.png", "image/png", &png, "");
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Authenticated but under-privileged → 403.
    let (_, cookie, _) = do_login(&state, "sam", "passwordpassword").await;
    let cookie = session_pair(&cookie.unwrap());
    let (ct, body) = multipart_image("p.png", "image/png", &png, "");
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn media_upload_rejects_oversized_alt_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A valid image, but an alt string far past the cap → rejected (would otherwise
    // bloat the row + the @vectorize source).
    let png = tiny_png();
    let alt = "x".repeat(3000);
    let (ct, body) = multipart_image("p.png", "image/png", &png, &alt);
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn media_upload_rejects_a_dimension_bomb() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A tiny file that DECLARES a 30000-wide canvas — rejected before it can be stored
    // and served to public viewers (whose browsers would decode it to a huge bitmap).
    let bomb = png_header(30_000, 1);
    let (ct, body) = multipart_image("bomb.png", "image/png", &bomb, "");
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn serving_a_missing_media_id_is_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    let req = Request::builder()
        .uri("/media/999999")
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn logout_clears_the_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/logout")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let cleared = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        cleared.contains("fp_session=;") && cleared.contains("Max-Age=0"),
        "logout must clear the cookie: {cleared}"
    );
}

// ---------------------------------------------------------------------------
// Per-author ownership scoping (EditOwnContent / Publish* gating / backfill)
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

/// The single `author` link of `post_id`, or `None` if unattributed.
async fn author_of(store: &Arc<dyn RhypeStore>, post_id: ObjectId) -> Option<ObjectId> {
    store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: post_id,
            field: "author".to_owned(),
        })
        .await
        .expect("get author links")
        .into_iter()
        .next()
        .map(|(id, _)| id)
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

/// PUT /admin/api/posts/{id} (save) → (status, body).
async fn do_save(
    state: &AppState,
    cookie: &str,
    id: u64,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{id}"))
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// GET /admin/api/posts → (status, body).
async fn do_list(state: &AppState, cookie: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// A save/create JSON body with the given title/slug/status and a one-paragraph body.
fn edit_body(title: &str, slug: &str, status: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "title": title,
        "slug": slug,
        "status": status,
        "block_tree": one_paragraph(text),
    })
}

/// Whether the listing contains a row for `id`.
fn list_has(list: &serde_json::Value, id: u64) -> bool {
    list.as_array()
        .expect("list is an array")
        .iter()
        .any(|p| p["id"].as_u64() == Some(id))
}

#[tokio::test]
async fn list_is_scoped_to_own_posts_for_a_lower_role() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "contributor").await;
    let bob = seed_user(&store, "bob", "hunter2hunter2", "contributor").await;

    let mine = seed_post(&store, "mine", Status::Draft).await;
    set_author(&store, mine, jane).await;
    let theirs = seed_post(&store, "theirs", Status::Draft).await;
    set_author(&store, theirs, bob).await;
    let orphan = seed_post(&store, "orphan", Status::Draft).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, list) = do_list(&state, &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list_has(&list, mine.0), "own post must be listed: {list}");
    assert!(
        !list_has(&list, theirs.0),
        "another author's post must NOT be listed: {list}"
    );
    assert!(
        !list_has(&list, orphan.0),
        "a null-author post must NOT be listed to a lower role: {list}"
    );
}

#[tokio::test]
async fn contributor_can_edit_and_submit_own_draft_but_not_publish() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "contributor").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A contributor may create a draft (attributed to them).
    let (status, body) = do_create(
        &state,
        &cookie,
        edit_body("Draft dispatch", "draft-dispatch", "draft", "rough notes"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "contributor create draft: {body}");
    let id = body["id"].as_u64().unwrap();

    // Edit the body, still a draft → OK.
    let (status, _) = do_save(
        &state,
        &cookie,
        id,
        edit_body("Draft dispatch", "draft-dispatch", "draft", "revised notes"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "contributor edits own draft");

    // Submit for review (draft → pending) → OK (no publish cap needed).
    let (status, _) = do_save(
        &state,
        &cookie,
        id,
        edit_body(
            "Draft dispatch",
            "draft-dispatch",
            "pending",
            "ready for review",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "contributor submits for review");

    // But publishing own content is forbidden (lacks PublishOwnContent).
    let (status, _) = do_save(
        &state,
        &cookie,
        id,
        edit_body(
            "Draft dispatch",
            "draft-dispatch",
            "published",
            "trying to go live",
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a contributor must not publish their own post"
    );

    // And creating a post directly in a published state is likewise forbidden.
    let (status, _) = do_create(
        &state,
        &cookie,
        edit_body("Instant", "instant", "published", "body"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a contributor must not create a published post"
    );
}

#[tokio::test]
async fn a_lower_role_cannot_read_or_edit_anothers_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "contributor").await;
    let bob = seed_user(&store, "bob", "hunter2hunter2", "author").await;

    let theirs = seed_post(&store, "bobs-post", Status::Draft).await;
    set_author(&store, theirs, bob).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A denial on the id endpoints is 404, not 403, so it can't be told apart from a
    // missing id — the id space of others' (unpublished) posts stays hidden.
    let (status, _) = do_get(&state, &cookie, theirs.0).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cannot open another's post");

    let (status, _) = do_save(
        &state,
        &cookie,
        theirs.0,
        edit_body("Hijack", "bobs-post", "draft", "not mine"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cannot save another's post");

    // Existence oracle is closed: a genuinely nonexistent id returns the SAME 404, so
    // the two cases are indistinguishable to a lower role.
    let (missing, _) = do_get(&state, &cookie, 999_999).await;
    assert_eq!(missing, StatusCode::NOT_FOUND, "a missing id is also 404");

    // The post is untouched: still authored by bob, original slug.
    assert_eq!(author_of(&store, theirs).await, Some(bob));
}

#[tokio::test]
async fn an_author_may_publish_their_own_content() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "amy", "hunter2hunter2", "author").await;
    let (_, cookie, _) = do_login(&state, "amy", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // Create a draft, then publish it → both OK (Author has PublishOwnContent).
    let (status, body) = do_create(
        &state,
        &cookie,
        edit_body("Amy's piece", "amys-piece", "draft", "draft body"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "author create draft: {body}");
    let id = body["id"].as_u64().unwrap();

    let (status, _) = do_save(
        &state,
        &cookie,
        id,
        edit_body("Amy's piece", "amys-piece", "published", "final body"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "author publishes own draft");

    let (_, detail) = do_get(&state, &cookie, id).await;
    assert_eq!(detail["status"], "published");

    // Creating straight into a published state is also allowed for an author.
    let (status, _) = do_create(
        &state,
        &cookie,
        edit_body("Straight to press", "straight", "published", "body"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "author creates a published post");
}

#[tokio::test]
async fn editor_backfills_a_null_author_on_open_and_on_save() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ed = seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_user(&store, "jane", "hunter2hunter2", "contributor").await;

    let opened = seed_post(&store, "legacy-opened", Status::Draft).await;
    let saved = seed_post(&store, "legacy-saved", Status::Draft).await;
    assert_eq!(author_of(&store, opened).await, None, "starts null-author");

    // A contributor can neither see nor open a null-author post (a denial reads as 404,
    // hiding the orphan's existence).
    let (_, jcookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let jcookie = session_pair(&jcookie.unwrap());
    let (status, _) = do_get(&state, &jcookie, opened.0).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a contributor cannot open an orphaned post"
    );
    assert_eq!(
        author_of(&store, opened).await,
        None,
        "a denied open must NOT stamp an author"
    );

    // An editor opening it claims authorship (backfill-on-touch).
    let (_, ecookie, _) = do_login(&state, "ed", "hunter2hunter2").await;
    let ecookie = session_pair(&ecookie.unwrap());
    let (status, _) = do_get(&state, &ecookie, opened.0).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        author_of(&store, opened).await,
        Some(ed),
        "opening a null-author post backfills the opener as author"
    );

    // Saving a (different) orphan the editor never opened also backfills.
    let (status, _) = do_save(
        &state,
        &ecookie,
        saved.0,
        edit_body("Legacy saved", "legacy-saved", "draft", "edited by editor"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        author_of(&store, saved).await,
        Some(ed),
        "saving a null-author post backfills the editor as author"
    );
}

// ---------------------------------------------------------------------------
// Site settings (GET/PUT /admin/api/settings — ManageSettings)
// ---------------------------------------------------------------------------

/// GET /admin/api/settings → (status, body).
async fn do_get_settings(state: &AppState, cookie: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri("/admin/api/settings")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// PUT /admin/api/settings with `{ "values": … }` → (status, body).
async fn do_put_settings(
    state: &AppState,
    cookie: &str,
    values: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("PUT")
        .uri("/admin/api/settings")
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

#[tokio::test]
async fn settings_get_returns_schema_and_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, body) = do_get_settings(&state, &cookie).await;
    assert_eq!(status, StatusCode::OK, "settings body: {body}");
    // The declarative schema is shipped (sections with fields)...
    assert!(body["schema"]["sections"].is_array());
    assert!(
        body["schema"]["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "identity"),
        "schema must carry the identity section: {body}"
    );
    // ...and every key has a value seeded from its default (no rows stored yet).
    assert_eq!(body["values"]["reading.posts_per_page"], 10);
    assert_eq!(body["values"]["reading.search_engine_visible"], true);
    assert_eq!(body["values"]["site.timezone"], "UTC");
    assert_eq!(body["values"]["site.title"], "");
}

#[tokio::test]
async fn settings_put_persists_and_get_reflects() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, body) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({
            "site.title": "The Foundry",
            "site.url": "https://foundry.example",
            "reading.posts_per_page": 25,
            "reading.search_engine_visible": false,
            "site.date_format": "Y-m-d",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put body: {body}");
    // The PUT response already reflects the new values (client re-syncs from it).
    assert_eq!(body["values"]["site.title"], "The Foundry");
    assert_eq!(body["values"]["reading.posts_per_page"], 25);
    assert_eq!(body["values"]["reading.search_engine_visible"], false);

    // A fresh GET reads them back from the store.
    let (_, got) = do_get_settings(&state, &cookie).await;
    assert_eq!(got["values"]["site.title"], "The Foundry");
    assert_eq!(got["values"]["site.url"], "https://foundry.example");
    assert_eq!(got["values"]["site.date_format"], "Y-m-d");

    // Directly in the store: exactly ONE Setting row per key, value JSON-encoded as
    // a String, autoload set (no duplicate rows accumulated across the two writes).
    let rows = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("site.title".to_owned()),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "one Setting row per key, not accumulating");
    assert!(
        matches!(rows[0].get("value"), Some(Value::String(s)) if s == "\"The Foundry\""),
        "value is stored as a JSON-encoded String: {:?}",
        rows[0].get("value")
    );
    assert!(matches!(rows[0].get("autoload"), Some(Value::Bool(true))));

    // A second PUT of the same key updates in place (still one row).
    let _ = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.title": "Reforged" }),
    )
    .await;
    let rows = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("site.title".to_owned()),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "an update must not create a second row");
}

#[tokio::test]
async fn settings_put_rejects_invalid_values() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A javascript: URL is rejected by the shared href policy → 400, nothing stored.
    let (status, _) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.url": "javascript:alert(1)" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unsafe URL must 400");

    // An out-of-vocabulary select value is rejected.
    let (status, _) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.timezone": "Mars/Olympus" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad option must 400");

    // Nothing was persisted for the rejected keys (a fresh GET still shows defaults).
    let (_, got) = do_get_settings(&state, &cookie).await;
    assert_eq!(got["values"]["site.url"], "");
    assert_eq!(got["values"]["site.timezone"], "UTC");
}

#[tokio::test]
async fn settings_put_ignores_unknown_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A key the schema doesn't declare is silently dropped, not persisted.
    let (status, _) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.title": "ok", "evil.injected": "payload" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rows = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("evil.injected".to_owned()),
            limit: Some(1),
        })
        .await
        .unwrap();
    assert!(rows.is_empty(), "an unknown key must never be persisted");
}

#[tokio::test]
async fn settings_require_manage_settings_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    // An editor is high-privilege for content but LACKS ManageSettings (admin-only).
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let (_, cookie, _) = do_login(&state, "ed", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (get_status, _) = do_get_settings(&state, &cookie).await;
    assert_eq!(
        get_status,
        StatusCode::FORBIDDEN,
        "editor cannot read settings"
    );
    let (put_status, _) =
        do_put_settings(&state, &cookie, serde_json::json!({ "site.title": "nope" })).await;
    assert_eq!(
        put_status,
        StatusCode::FORBIDDEN,
        "editor cannot write settings"
    );

    // No session at all → 401.
    let req = Request::builder()
        .uri("/admin/api/settings")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn editor_edits_others_post_without_reassigning_the_author() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let bob = seed_user(&store, "bob", "hunter2hunter2", "contributor").await;

    let post = seed_post(&store, "bobs-work", Status::Draft).await;
    set_author(&store, post, bob).await;

    let (_, cookie, _) = do_login(&state, "ed", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // The editor may open + publish another author's post (EditOthers + PublishOthers)...
    let (status, _) = do_get(&state, &cookie, post.0).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = do_save(
        &state,
        &cookie,
        post.0,
        edit_body(
            "Bob's work",
            "bobs-work",
            "published",
            "editor published it",
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "an editor may publish others' content"
    );

    // ...but the author link stays with bob (backfill only fills a NULL author).
    assert_eq!(
        author_of(&store, post).await,
        Some(bob),
        "editing an attributed post must not reassign its author"
    );
}

// ---------------------------------------------------------------------------
// Draft preview (GET /admin/preview/{id}) — WordPress-style new-tab preview
// ---------------------------------------------------------------------------

/// Read a response body as UTF-8 text (the preview route returns HTML, not JSON).
async fn to_text(resp: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .expect("collect body");
    String::from_utf8(bytes.to_vec()).expect("utf8 body")
}

/// Build a `GET /admin/preview/{id}` request, with or without a session cookie.
fn preview_req(cookie: Option<&str>, id: u64) -> Request<Body> {
    let mut b = Request::builder().uri(format!("/admin/preview/{id}"));
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    b.body(Body::empty()).unwrap()
}

/// The preview renders an UNPUBLISHED draft through the real public theme — the
/// publish gate that hides it from the public site is bypassed — carrying the
/// preview banner, a forced `noindex`, and no-store / X-Robots-Tag headers.
#[tokio::test]
async fn preview_renders_a_draft_through_the_real_theme() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post = seed_post(&store, "hidden-draft", Status::Draft).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // The public path hides a draft (404) ...
    let public = router(state.clone())
        .oneshot(
            Request::builder()
                .uri("/hidden-draft")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        public.status(),
        StatusCode::NOT_FOUND,
        "a draft must not be publicly served"
    );

    // ... but the authenticated preview renders it.
    let resp = router(state.clone())
        .oneshot(preview_req(Some(&cookie), post.0))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "the author can preview a draft"
    );
    assert_eq!(
        resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store",
        "a preview must not be stored by a shared cache"
    );
    assert_eq!(
        resp.headers().get("x-robots-tag").unwrap(),
        "noindex, nofollow",
        "a preview must never be indexed"
    );

    let html = to_text(resp).await;
    assert!(
        html.contains("original body"),
        "the draft body must be rendered through the theme: {html}"
    );
    assert!(
        html.contains("preview-bar"),
        "the chrome must show the preview banner"
    );
    assert!(
        html.contains(r#"name="robots" content="noindex"#),
        "the preview chrome must emit a noindex meta"
    );
    assert!(
        !html.contains(r#"id="fp-comments""#),
        "the comments island must be suppressed in a draft preview"
    );
}

/// The preview route is session-guarded: no cookie → 401 (never a leaked page).
#[tokio::test]
async fn preview_requires_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let post = seed_post(&store, "hidden-draft", Status::Draft).await;

    let resp = router(state)
        .oneshot(preview_req(None, post.0))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// A lower role previewing another author's draft gets **404** (not 403) — the same
/// existence-oracle guard as `get_one`, so it can't confirm the draft exists.
#[tokio::test]
async fn preview_of_another_authors_draft_is_404_for_a_contributor() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "contributor").await;
    let bob = seed_user(&store, "bob", "hunter2hunter2", "contributor").await;
    let _ = jane;
    let theirs = seed_post(&store, "bobs-draft", Status::Draft).await;
    set_author(&store, theirs, bob).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let resp = router(state)
        .oneshot(preview_req(Some(&cookie), theirs.0))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "a contributor must not preview another author's draft"
    );
}

/// Previewing a non-existent post id is a clean 404.
#[tokio::test]
async fn preview_of_a_missing_post_is_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let resp = router(state)
        .oneshot(preview_req(Some(&cookie), 999_999))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// Plugin config (GET /admin/api/plugins, GET/PUT /admin/api/plugins/{id}/settings
// — ManagePlugins). Uses a fake PluginCatalog so the tests need no built wasm.
// ---------------------------------------------------------------------------

/// A `PluginCatalog` double: one configurable plugin (`demo`) and one that ships no
/// settings (`plain`).
struct FakeCatalog;

impl ferropress_render_form::PluginCatalog for FakeCatalog {
    fn plugins(&self) -> Vec<ferropress_render_form::PluginDescriptor> {
        // Intentionally NOT name-sorted, to prove the handler sorts.
        vec![
            ferropress_render_form::PluginDescriptor {
                id: "plain".to_owned(),
                name: "Plain".to_owned(),
                has_settings: false,
            },
            ferropress_render_form::PluginDescriptor {
                id: "demo".to_owned(),
                name: "Demo".to_owned(),
                has_settings: true,
            },
        ]
    }

    fn settings_schema(&self, id: &str) -> Option<ferropress_render_form::FormSchema> {
        (id == "demo").then(demo_schema)
    }
}

/// A compact demo schema exercising a Select (vocabulary gate) and a bounded Number
/// (clamp), mirroring what a real plugin ships.
fn demo_schema() -> ferropress_render_form::FormSchema {
    use ferropress_render_form::{Choice, ControlKind, Field, FormSchema, FormSection};
    FormSchema {
        sections: vec![FormSection {
            id: "appearance".to_owned(),
            title: "Appearance".to_owned(),
            help: None,
            fields: vec![
                Field {
                    key: "variant".to_owned(),
                    label: "Variant".to_owned(),
                    help: None,
                    default: serde_json::json!("info"),
                    widget: ControlKind::Select {
                        options: vec![
                            Choice {
                                value: "info".to_owned(),
                                label: "Info".to_owned(),
                            },
                            Choice {
                                value: "warn".to_owned(),
                                label: "Warn".to_owned(),
                            },
                        ],
                    },
                    visible_when: None,
                },
                Field {
                    key: "count".to_owned(),
                    label: "Count".to_owned(),
                    help: None,
                    default: serde_json::json!(3),
                    widget: ControlKind::Number {
                        min: Some(1.0),
                        max: Some(10.0),
                        step: Some(1.0),
                        unit: None,
                    },
                    visible_when: None,
                },
            ],
        }],
    }
}

fn boot_with_plugins(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let (store, state) = boot(dir);
    (store, state.with_plugin_catalog(Arc::new(FakeCatalog)))
}

async fn admin_cookie(state: &AppState, store: &Arc<dyn RhypeStore>) -> String {
    seed_user(store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(state, "jane", "hunter2hunter2").await;
    session_pair(&cookie.unwrap())
}

async fn get_uri(state: &AppState, uri: &str, cookie: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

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

#[tokio::test]
async fn plugins_list_returns_sorted_and_gated() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (status, body) = get_uri(&state, "/admin/api/plugins", &cookie).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let arr = body.as_array().expect("array");
    // Sorted by name: Demo before Plain.
    assert_eq!(arr[0]["id"], "demo");
    assert_eq!(arr[0]["name"], "Demo");
    assert_eq!(arr[0]["has_settings"], true);
    assert_eq!(arr[1]["id"], "plain");
    assert_eq!(arr[1]["has_settings"], false);

    // No session → 401.
    let (status, _) = get_uri(&state, "/admin/api/plugins", "session=bogus").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn plugin_settings_get_schema_defaults_and_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (status, body) = get_uri(&state, "/admin/api/plugins/demo/settings", &cookie).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["schema"]["sections"].is_array());
    // Values are the schema defaults (no rows stored yet).
    assert_eq!(body["values"]["variant"], "info");
    assert_eq!(body["values"]["count"], 3);

    // An unknown plugin id → 404 (before any store access).
    let (status, _) = get_uri(&state, "/admin/api/plugins/nope/settings", &cookie).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A plugin that ships no settings form → 404.
    let (status, _) = get_uri(&state, "/admin/api/plugins/plain/settings", &cookie).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn plugin_settings_put_persists_namespaced_reflects_and_coerces() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // A valid select value + an out-of-range number (clamped to max 10).
    let (status, body) = do_put_plugin_settings(
        &state,
        "demo",
        &cookie,
        serde_json::json!({ "variant": "warn", "count": 99 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["values"]["variant"], "warn");
    assert_eq!(body["values"]["count"], 10, "number clamped to max");

    // Persisted under the host-owned namespace `plugin.demo.*` — NOT the bare key,
    // and NOT any `site.*` key.
    let namespaced = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String(ferropress_core::entity::plugin_setting_key(
                "demo", "variant",
            )),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(namespaced.len(), 1, "one namespaced row");
    assert!(
        matches!(namespaced[0].get("value"), Some(Value::String(s)) if s == "\"warn\""),
        "value JSON-encoded under the plugin namespace: {:?}",
        namespaced[0].get("value")
    );
    // No BARE `variant` row leaked into the global namespace.
    let bare = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("variant".to_owned()),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert!(
        bare.is_empty(),
        "a bare (un-namespaced) key must never be written"
    );

    // A fresh GET reflects the stored, namespaced values.
    let (_, got) = get_uri(&state, "/admin/api/plugins/demo/settings", &cookie).await;
    assert_eq!(got["values"]["variant"], "warn");
    assert_eq!(got["values"]["count"], 10);
}

#[tokio::test]
async fn plugin_settings_put_rejects_bad_and_ignores_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // Out-of-vocabulary select value → 400, nothing stored.
    let (status, _) = do_put_plugin_settings(
        &state,
        "demo",
        &cookie,
        serde_json::json!({ "variant": "bogus" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Unknown key is dropped (schema is the whitelist); the valid key still applies.
    let (status, body) = do_put_plugin_settings(
        &state,
        "demo",
        &cookie,
        serde_json::json!({ "variant": "warn", "evil.rce": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["values"]["variant"], "warn");
    // Nothing persisted for the unknown key under the plugin namespace.
    let evil = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String(ferropress_core::entity::plugin_setting_key(
                "demo", "evil.rce",
            )),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert!(evil.is_empty(), "unknown keys must never be persisted");

    // Writing to an unknown plugin id → 404 (no write path for an un-cataloged id).
    let (status, _) = do_put_plugin_settings(
        &state,
        "nope",
        &cookie,
        serde_json::json!({ "variant": "warn" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn plugin_config_requires_manage_plugins_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(tmp.path());
    // An editor is high-privilege for content but LACKS ManagePlugins (admin-only).
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let (_, cookie, _) = do_login(&state, "ed", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, _) = get_uri(&state, "/admin/api/plugins", &cookie).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "list gated on ManagePlugins");

    let (status, _) = get_uri(&state, "/admin/api/plugins/demo/settings", &cookie).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "get gated on ManagePlugins");

    let (status, _) = do_put_plugin_settings(
        &state,
        "demo",
        &cookie,
        serde_json::json!({ "variant": "warn" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "put gated on ManagePlugins");
}

/// The media library is authorship-scoped like the post list: an Author sees only the
/// media they uploaded, while an Editor (`EditOthersContent`) sees the whole library.
#[tokio::test]
async fn media_list_is_scoped_to_the_uploader_for_authors() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());

    let author_a = seed_user(&store, "aya", "passwordpassword", "author").await;
    let author_b = seed_user(&store, "ben", "passwordpassword", "author").await;
    seed_user(&store, "edi", "passwordpassword", "editor").await;

    let media_a = seed_media(&store, "aaaaaaaa").await;
    let media_b = seed_media(&store, "bbbbbbbb").await;
    link_uploader(&store, media_a, author_a).await;
    link_uploader(&store, media_b, author_b).await;

    // Author A sees ONLY their own upload.
    let (_, cookie_a, _) = do_login(&state, "aya", "passwordpassword").await;
    let (status, body) = do_media_list(&state, &session_pair(&cookie_a.unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<u64> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_u64().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![media_a.0],
        "an author must see only their own uploaded media"
    );

    // The editor sees the WHOLE library.
    let (_, cookie_e, _) = do_login(&state, "edi", "passwordpassword").await;
    let (status, body) = do_media_list(&state, &session_pair(&cookie_e.unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let mut ids: Vec<u64> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_u64().unwrap())
        .collect();
    ids.sort_unstable();
    let mut want = vec![media_a.0, media_b.0];
    want.sort_unstable();
    assert_eq!(ids, want, "an editor must see the whole media library");
}

// ---------------------------------------------------------------------------
// Pages: hierarchy, cascade + redirects, cross-entity uniqueness, preview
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

#[tokio::test]
async fn page_create_get_save_roundtrip_and_nested_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // A top-level page: path == slug.
    let about = create_page(&state, &cookie, "about", None, "published").await;
    assert_eq!(page_path(&store, about).await, "about");

    // A child: path == parent/child.
    let team = create_page(&state, &cookie, "team", Some(about), "published").await;
    assert_eq!(page_path(&store, team).await, "about/team");

    // GET the child back with its hierarchy meta.
    let (code, detail) = req(
        &state,
        "GET",
        &format!("/admin/api/pages/{team}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(detail["path"], "about/team");
    assert_eq!(detail["parent"], about);

    // Save an edit that doesn't move the page (title only) — path unchanged, no redirect.
    let (code, _) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{team}"),
        &cookie,
        Some(serde_json::json!({
            "title": "The Team, Renamed",
            "slug": "team",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": about,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(page_path(&store, team).await, "about/team");
    assert!(
        all_redirects(&store).await.is_empty(),
        "a non-move save writes no redirect"
    );
}

#[tokio::test]
async fn renaming_a_parent_cascades_descendant_paths_and_records_redirects() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // about -> team -> history (three deep), all published.
    let about = create_page(&state, &cookie, "about", None, "published").await;
    let team = create_page(&state, &cookie, "team", Some(about), "published").await;
    let history = create_page(&state, &cookie, "history", Some(team), "published").await;
    assert_eq!(page_path(&store, history).await, "about/team/history");

    // Rename the ROOT about -> company. Descendants must re-path.
    let (code, body) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{about}"),
        &cookie,
        Some(serde_json::json!({
            "title": "Company",
            "slug": "company",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "rename: {body}");
    assert_eq!(body["path"], "company");
    assert_eq!(page_path(&store, team).await, "company/team");
    assert_eq!(page_path(&store, history).await, "company/team/history");

    // A 301 is recorded for the root AND each descendant's old→new path.
    let redirects = all_redirects(&store).await;
    assert!(
        redirects.contains(&("/about".to_owned(), "/company".to_owned())),
        "{redirects:?}"
    );
    assert!(
        redirects.contains(&("/about/team".to_owned(), "/company/team".to_owned())),
        "{redirects:?}"
    );
    assert!(
        redirects.contains(&(
            "/about/team/history".to_owned(),
            "/company/team/history".to_owned()
        )),
        "{redirects:?}"
    );
}

#[tokio::test]
async fn self_parent_and_cycle_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let a = create_page(&state, &cookie, "a", None, "draft").await;
    let b = create_page(&state, &cookie, "b", Some(a), "draft").await;

    // Self-parent → 400.
    let (code, _) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{a}"),
        &cookie,
        Some(serde_json::json!({
            "title": "A", "slug": "a", "status": "draft",
            "block_tree": one_paragraph("x"), "parent": a,
        })),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::BAD_REQUEST,
        "a page can't be its own parent"
    );

    // Re-parent a under its own descendant b → cycle → 400.
    let (code, _) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{a}"),
        &cookie,
        Some(serde_json::json!({
            "title": "A", "slug": "a", "status": "draft",
            "block_tree": one_paragraph("x"), "parent": b,
        })),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::BAD_REQUEST,
        "re-parenting into a cycle is rejected"
    );
}

#[tokio::test]
async fn slug_charset_and_template_are_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // A slug with a '/' forges hierarchy → 400.
    let (code, _) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "X", "slug": "a/b", "status": "draft", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "a slug with '/' is rejected");

    // An unknown template → 400.
    let (code, _) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "X", "slug": "good", "status": "draft",
            "block_tree": one_paragraph("x"), "template": "no-such-template",
        })),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::BAD_REQUEST,
        "an unknown template is rejected"
    );

    // The registered full-width template is accepted + stored.
    let (code, body) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "Wide", "slug": "wide", "status": "draft",
            "block_tree": one_paragraph("x"), "template": "page-wide",
        })),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::OK,
        "a registered template is accepted: {body}"
    );
    let id = body["id"].as_u64().unwrap();
    let (_, detail) = req(
        &state,
        "GET",
        &format!("/admin/api/pages/{id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(detail["template"], "page-wide");
}

#[tokio::test]
async fn cross_entity_slug_and_path_collisions_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // A post already owns the slug "team".
    seed_post(&store, "team", Status::Published).await;
    // Creating a top-level PAGE at path "team" collides → 409.
    let (code, _) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "Team", "slug": "team", "status": "draft", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::CONFLICT,
        "a page path can't collide with a post slug"
    );

    // A page owns path "docs". Creating a POST with slug "docs" collides → 409 (symmetric).
    create_page(&state, &cookie, "docs", None, "published").await;
    let (code, _) = req(
        &state,
        "POST",
        "/admin/api/posts",
        &cookie,
        Some(serde_json::json!({
            "title": "Docs", "slug": "docs", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        code,
        StatusCode::CONFLICT,
        "a post slug can't collide with a page path"
    );
}

#[tokio::test]
async fn page_access_is_404_for_a_non_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let admin = admin_cookie(&state, &store).await;
    // The admin creates a page.
    let page = create_page(&state, &admin, "secret", None, "draft").await;

    // A contributor (edits only their OWN content) must get 404 — not 403 — on someone else's
    // page, so the id endpoint isn't an existence oracle.
    seed_user(&store, "carol", "hunter2hunter2", "contributor").await;
    let (_, cookie, _) = do_login(&state, "carol", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());
    let (code, _) = req(
        &state,
        "GET",
        &format!("/admin/api/pages/{page}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::NOT_FOUND, "a non-owner sees 404, not 403");
}

#[tokio::test]
async fn page_preview_renders_a_draft_uncached_and_noindex() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let page = create_page(&state, &cookie, "draft-page", None, "draft").await;

    let req_p = Request::builder()
        .method("GET")
        .uri(format!("/admin/preview/page/{page}"))
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req_p).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "a draft page previews");
    assert_eq!(
        resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        resp.headers().get("X-Robots-Tag").unwrap(),
        "noindex, nofollow"
    );
    let html = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        html.contains("<!doctype html>"),
        "the real theme chrome renders"
    );
    assert!(html.contains("Preview"), "the preview banner shows");
}

// ---------------------------------------------------------------------------
// Nav menus
// ---------------------------------------------------------------------------

/// Issue an authed admin request with an optional JSON body; return (status, json).
async fn send(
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

#[tokio::test]
async fn menu_crud_and_whole_tree_reconcile_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    seed_user(&_store, "boss", "pw-boss-1234", "administrator").await;
    let (_s, set_cookie, _b) = do_login(&state, "boss", "pw-boss-1234").await;
    let cookie = session_pair(&set_cookie.unwrap());

    // Create a menu.
    let (s, body) = send(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Primary Navigation" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "create menu: {body}");
    let menu_id = body["id"].as_u64().unwrap();
    assert_eq!(body["slug"], "primary-navigation");

    // PUT a nested tree, deliberately child-before-parent in the payload.
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "items": [
            { "client_id": "c-sub", "parent_client_id": "c-reads", "label": "Sub",
              "target": { "kind": "custom", "url": "/reads/sub" }, "new_tab": true },
            { "client_id": "c-home", "label": "Home", "target": { "kind": "custom", "url": "/" } },
            { "client_id": "c-reads", "label": "Reads", "target": { "kind": "custom", "url": "/reads" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "put items: {body}");
    // The PUT returns the reconciled MenuDetail (authoritative save result), not a bare
    // count — every just-created item carries its real id in this same response.
    assert_eq!(body["items"].as_array().unwrap().len(), 3);
    assert!(
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["id"].is_u64()),
        "the save response assigns a real id to every item"
    );

    // GET it back: 3 items, Sub nested under Reads, new_tab preserved.
    let (s, body) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let reads = items.iter().find(|i| i["label"] == "Reads").unwrap();
    let sub = items.iter().find(|i| i["label"] == "Sub").unwrap();
    assert_eq!(
        sub["parent_client_id"], reads["client_id"],
        "Sub nests under Reads"
    );
    assert_eq!(sub["new_tab"], true);
    let reads_id = reads["id"].as_u64().unwrap();

    // Re-PUT dropping Sub, keeping the two top-level ids stable (update-in-place).
    let home_id = items.iter().find(|i| i["label"] == "Home").unwrap()["id"]
        .as_u64()
        .unwrap();
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "items": [
            { "id": home_id, "client_id": "h", "label": "Home", "target": { "kind": "custom", "url": "/" } },
            { "id": reads_id, "client_id": "r", "label": "Reads", "target": { "kind": "custom", "url": "/reads" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "re-put: {body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 2);
    let (_s, body) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    let ids: Vec<u64> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_u64().unwrap())
        .collect();
    assert!(
        ids.contains(&home_id) && ids.contains(&reads_id),
        "existing ids stayed stable"
    );
    assert_eq!(ids.len(), 2, "Sub was removed");

    // Delete the menu → 204, then it 404s.
    let (s, _b) = send(
        &state,
        "DELETE",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _b) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn menu_endpoints_guard_capability_and_reject_bad_input() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    seed_user(&_store, "boss", "pw-boss-1234", "administrator").await;
    seed_user(&_store, "contrib", "pw-contrib-12", "contributor").await;
    let (_s, admin_cookie, _b) = do_login(&state, "boss", "pw-boss-1234").await;
    let admin_cookie = session_pair(&admin_cookie.unwrap());
    let (_s, contrib_cookie, _b) = do_login(&state, "contrib", "pw-contrib-12").await;
    let contrib_cookie = session_pair(&contrib_cookie.unwrap());

    // Capability gate: a Contributor lacks ManageMenus → 403.
    let (s, _b) = send(&state, "GET", "/admin/api/menus", &contrib_cookie, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // No session → 401.
    let (s, _b) = send(&state, "GET", "/admin/api/menus", "", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Admin creates a menu to target with bad PUTs.
    let (_s, body) = send(
        &state,
        "POST",
        "/admin/api/menus",
        &admin_cookie,
        Some(serde_json::json!({ "name": "Main" })),
    )
    .await;
    let menu_id = body["id"].as_u64().unwrap();

    // A javascript: custom URL is rejected (400) and nothing is written.
    let (s, _b) = send(&state, "PUT", &format!("/admin/api/menus/{menu_id}/items"), &admin_cookie,
        Some(serde_json::json!({ "items": [
            { "client_id": "x", "label": "X", "target": { "kind": "custom", "url": "javascript:alert(1)" } }
        ]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // An item id not belonging to this menu is rejected.
    let (s, _b) = send(&state, "PUT", &format!("/admin/api/menus/{menu_id}/items"), &admin_cookie,
        Some(serde_json::json!({ "items": [
            { "id": 999999, "client_id": "z", "label": "Z", "target": { "kind": "custom", "url": "/z" } }
        ]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // The failed PUTs left the menu empty.
    let (_s, body) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &admin_cookie,
        None,
    )
    .await;
    assert_eq!(body["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn menu_link_candidates_are_published_only_searched_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;

    // Two published posts, one draft post, one published page.
    seed_post(&store, "iron-oxide", Status::Published).await;
    seed_post(&store, "bronze-age", Status::Published).await;
    seed_post(&store, "secret-draft", Status::Draft).await;
    create_page(&state, &cookie, "about", None, "published").await;

    // B2(b): two taxonomies, a root + child category (depth-ordered) and a root tag.
    let cat_id = seed_taxonomy(&store, "category", true, true).await;
    let tag_id = seed_taxonomy(&store, "tag", false, true).await;
    let fiction_id = seed_term(&store, cat_id, "fiction", "Fiction", None).await;
    let space_opera_id = seed_term(
        &store,
        cat_id,
        "space-opera",
        "Space Opera",
        Some(fiction_id),
    )
    .await;
    let bronze_tag_id = seed_term(&store, tag_id, "bronze", "Bronze", None).await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    // All candidates: the two published posts (never the draft), the page with its
    // path href, and every live term across BOTH taxonomies.
    let (s, body) = send(
        &state,
        "GET",
        "/admin/api/menus/link-candidates",
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "link-candidates: {body}");
    let posts = body["posts"].as_array().unwrap();
    let pages = body["pages"].as_array().unwrap();
    let terms = body["terms"].as_array().unwrap();
    let post_slugs: Vec<&str> = posts.iter().map(|p| p["href"].as_str().unwrap()).collect();
    assert!(post_slugs.contains(&"/iron-oxide") && post_slugs.contains(&"/bronze-age"));
    assert!(
        !post_slugs.contains(&"/secret-draft"),
        "a draft post must NOT be offered as a menu target: {post_slugs:?}"
    );
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0]["href"], "/about");
    assert_eq!(pages[0]["kind"], "page");
    assert_eq!(posts[0]["kind"], "post");
    assert_eq!(body["posts_truncated"], false);

    // B2(b): all three terms present, each carrying kind="term", the OWNING
    // taxonomy's key (so the client can split into Categories/Tags tabs), a
    // server-derived href (the client never re-derives it), and depth.
    assert_eq!(terms.len(), 3, "{terms:?}");
    let fiction_row = terms.iter().find(|t| t["id"] == fiction_id.0).unwrap();
    assert_eq!(fiction_row["kind"], "term");
    assert_eq!(fiction_row["taxonomy"], "category");
    assert_eq!(fiction_row["href"], "/category/fiction");
    assert_eq!(fiction_row["depth"], 0);
    let space_opera_row = terms.iter().find(|t| t["id"] == space_opera_id.0).unwrap();
    assert_eq!(space_opera_row["taxonomy"], "category");
    assert_eq!(space_opera_row["href"], "/category/fiction/space-opera");
    assert_eq!(
        space_opera_row["depth"], 1,
        "a child term indents under its parent: {space_opera_row}"
    );
    let bronze_tag_row = terms.iter().find(|t| t["id"] == bronze_tag_id.0).unwrap();
    assert_eq!(
        bronze_tag_row["taxonomy"], "tag",
        "a DIFFERENT taxonomy key: {bronze_tag_row}"
    );
    assert_eq!(bronze_tag_row["href"], "/tag/bronze");

    // Category rows precede the Fiction/Space Opera pair's own DFS order (parent
    // before child) — the hierarchy is never scrambled by an alphabetical sort.
    let fiction_pos = terms.iter().position(|t| t["id"] == fiction_id.0).unwrap();
    let space_opera_pos = terms
        .iter()
        .position(|t| t["id"] == space_opera_id.0)
        .unwrap();
    assert!(
        fiction_pos < space_opera_pos,
        "a parent must be listed before its child: {terms:?}"
    );

    // `q` filters by title/href (case-insensitive) across posts AND terms: only the
    // bronze post AND the bronze tag match "BRONZE" — Fiction/Space Opera don't.
    let (s, body) = send(
        &state,
        "GET",
        "/admin/api/menus/link-candidates?q=BRONZE",
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let posts = body["posts"].as_array().unwrap();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["href"], "/bronze-age");
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(
        terms.len(),
        1,
        "only the bronze TAG must match, not Fiction: {terms:?}"
    );
    assert_eq!(terms[0]["id"], bronze_tag_id.0);

    // `limit` bounds the Post slice and surfaces truncation.
    let (s, body) = send(
        &state,
        "GET",
        "/admin/api/menus/link-candidates?limit=1",
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["posts"].as_array().unwrap().len(), 1);
    assert_eq!(body["posts_truncated"], true);

    // Capability gate: a Contributor (no ManageMenus) → 403.
    seed_user(&store, "contrib", "pw-contrib-12", "contributor").await;
    let (_s, cc, _b) = do_login(&state, "contrib", "pw-contrib-12").await;
    let cc = session_pair(&cc.unwrap());
    let (s, _b) = send(&state, "GET", "/admin/api/menus/link-candidates", &cc, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn menu_item_resolved_sidecar_names_and_links_targets() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;

    // A published post, a draft page (title known, but no public href), and a live
    // term — plus an id no term will ever resolve to (the deleted-term case, B2(a)).
    let post_id = seed_post(&store, "iron-oxide", Status::Published).await;
    let page_id = create_page(&state, &cookie, "hidden", None, "draft").await;
    let tax_id = seed_taxonomy(&store, "category", true, true).await;
    let term_id = seed_term(&store, tax_id, "fiction", "Fiction", None).await;
    let deleted_term_id = term_id.0 + 9999; // never seeded — unresolvable by construction

    // B2(a) reads AppState::taxonomies live, not the store — the handle must be
    // wired for the term item's sidecar to resolve at all (the default/empty
    // handle a bare `boot()` gives would make EVERY term "deleted").
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    let (_s, body) = send(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Main" })),
    )
    .await;
    let menu_id = body["id"].as_u64().unwrap();

    let (s, detail) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "items": [
            { "client_id": "p", "label": "", "target": { "kind": "post", "id": post_id.0 } },
            { "client_id": "g", "label": "", "target": { "kind": "page", "id": page_id } },
            { "client_id": "c", "label": "Elsewhere", "target": { "kind": "custom", "url": "/x" } },
            { "client_id": "t", "label": "", "target": { "kind": "term", "id": term_id.0 } },
            { "client_id": "d", "label": "", "target": { "kind": "term", "id": deleted_term_id } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "put items: {detail}");
    let items = detail["items"].as_array().unwrap();
    // The server reassigns `client_id` to the persisted item's own store id on
    // write-back (not an echo of what was submitted), so items sharing a `target.
    // kind` (both term rows here) must be told apart by `target.id` instead.
    let by_target_id = |k: &str, tid: u64| {
        items
            .iter()
            .find(|i| i["target"]["kind"] == k && i["target"]["id"] == tid)
            .unwrap()
    };

    // Published post: resolved title from the post, href present (matches compose).
    let post_item = by_target_id("post", post_id.0);
    assert_eq!(post_item["resolved"]["title"], "Title iron-oxide");
    assert_eq!(post_item["resolved"]["href"], "/iron-oxide");

    // Draft page: title still resolves (so the editor names it), but NO href — the
    // editor's signal that it won't render in the live nav.
    let page_item = by_target_id("page", page_id);
    assert_eq!(page_item["resolved"]["title"], "Page hidden");
    assert!(
        page_item["resolved"]["href"].is_null(),
        "a draft target must resolve NO href: {page_item}"
    );

    // Custom item: no sidecar (its URL is already the target).
    let custom_item = items
        .iter()
        .find(|i| i["target"]["kind"] == "custom")
        .unwrap();
    assert!(custom_item["resolved"].is_null());

    // B2(a): a live term resolves its REAL name + its archive href — never the old
    // "Term #{id}" placeholder, never a store round-trip's worth of guessing.
    let term_item = by_target_id("term", term_id.0);
    assert_eq!(term_item["resolved"]["title"], "Fiction");
    assert_eq!(term_item["resolved"]["href"], "/category/fiction");
    // S4 fix-forward: the OWNING TAXONOMY's own label rides along too, so the
    // admin's row "kind" stamp can show it instead of the literal word "Term"
    // (SF14e) — `seed_taxonomy` sets `label` == `key` ("category") here.
    assert_eq!(
        term_item["resolved"]["taxonomy_label"], "category",
        "{term_item}"
    );

    // B2(a): an unresolvable term id mirrors the Post/Page "(deleted)" fallback
    // exactly — never an error, never the placeholder title, never a stray href.
    let deleted_item = by_target_id("term", deleted_term_id);
    assert_eq!(
        deleted_item["resolved"]["title"],
        format!("Term #{deleted_term_id} (deleted)")
    );
    assert!(
        deleted_item["resolved"]["href"].is_null(),
        "an unresolvable term must resolve NO href: {deleted_item}"
    );
    assert!(
        deleted_item["resolved"]["taxonomy_label"].is_null(),
        "an unresolvable term has no taxonomy to name either: {deleted_item}"
    );

    // Post/Page keep NO taxonomy_label — the field only ever appears for Term.
    assert!(post_item["resolved"]["taxonomy_label"].is_null());
    assert!(page_item["resolved"]["taxonomy_label"].is_null());
}

// ---------------------------------------------------------------------------
// Auto-add-new-pages hook (Increment 4, F3)
// ---------------------------------------------------------------------------

/// Create a menu (via the handler) and turn on its `auto_add_pages` flag. Returns the menu id.
async fn create_auto_add_menu(state: &AppState, cookie: &str, name: &str) -> u64 {
    let (st, m) = do_json(
        state,
        "POST",
        "/admin/api/menus",
        cookie,
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create menu: {m}");
    let id = m["id"].as_u64().unwrap();
    let (st, _) = do_json(
        state,
        "PUT",
        &format!("/admin/api/menus/{id}"),
        cookie,
        Some(serde_json::json!({ "name": name, "auto_add_pages": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "enable auto_add_pages");
    id
}

#[tokio::test]
async fn auto_add_appends_a_published_top_level_page_and_persists_the_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, sc, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&sc.unwrap());

    let menu_id = create_auto_add_menu(&state, &cookie, "Primary").await;

    // Publish a TOP-LEVEL page through the create handler.
    let (st, p) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "The World", "slug": "the-world", "status": "published",
            "block_tree": one_paragraph("hi"), "parent": null,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create page: {p}");
    let page_id = p["id"].as_u64().unwrap();

    // The menu now holds exactly one item pointing at that page, labeled with its title.
    let (auto, n) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert!(auto, "the flag must round-trip as true");
    assert_eq!(n, 1, "exactly one auto-added item for the page");

    // A later rename PUT that omits `auto_add_pages` must PRESERVE the flag (meta read-merge,
    // not clobber) — else the item-save path could silently lose it.
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        Some(serde_json::json!({ "name": "Main Nav" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (auto2, _) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert!(
        auto2,
        "omitting auto_add_pages in a rename must not clear it"
    );
}

#[tokio::test]
async fn auto_add_is_idempotent_and_selective() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, sc, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&sc.unwrap());

    let on = create_auto_add_menu(&state, &cookie, "Auto").await;

    // A menu WITHOUT the flag must never be touched.
    let (st, m) = do_json(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Manual" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{m}");
    let off = m["id"].as_u64().unwrap();

    // Seed a published page directly, then fire the hook TWICE — the dup-guard must add it once.
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String("guide".to_owned()));
    f.insert("path".to_owned(), Value::String("/guide".to_owned()));
    f.insert("title".to_owned(), Value::String("Guide".to_owned()));
    f.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    f.insert("block_tree".to_owned(), Value::Json(one_paragraph("x")));
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    let page_id = store
        .create(&TypeName::from(PAGE_TYPE), f)
        .await
        .expect("seed page")
        .0;

    crate::admin::menus::auto_add_top_level_page(&state, page_id, "Guide").await;
    crate::admin::menus::auto_add_top_level_page(&state, page_id, "Guide").await;

    let (_, n_on) = page_items_in_menu(&state, &cookie, on, page_id).await;
    assert_eq!(
        n_on, 1,
        "dup-guard: the flagged menu holds exactly one copy"
    );
    let (_, n_off) = page_items_in_menu(&state, &cookie, off, page_id).await;
    assert_eq!(n_off, 0, "a non-auto-add menu is never touched");
}

#[tokio::test]
async fn auto_add_fires_on_a_draft_to_publish_transition_not_a_plain_resave() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, sc, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&sc.unwrap());

    let menu_id = create_auto_add_menu(&state, &cookie, "Primary").await;

    // Create the page as a DRAFT top-level page → NOT auto-added (nothing published yet).
    let (st, p) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "Bio", "slug": "bio", "status": "draft",
            "block_tree": one_paragraph("hi"), "parent": null,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p}");
    let page_id = p["id"].as_u64().unwrap();
    let (_, n0) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert_eq!(n0, 0, "a draft page is not auto-added");

    // Save → published: the draft→publish transition fires the hook once.
    let publish = serde_json::json!({
        "title": "Bio", "slug": "bio", "status": "published",
        "block_tree": one_paragraph("hi"), "parent": null, "menu_order": 0,
    });
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{page_id}"),
        &cookie,
        Some(publish.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, n1) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert_eq!(n1, 1, "publish transition auto-adds the page");

    // A plain re-save of the already-published top-level page is NOT a transition → no second add.
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{page_id}"),
        &cookie,
        Some(publish),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, n2) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert_eq!(n2, 1, "an ordinary re-save must not add a duplicate");
}

// ---------------------------------------------------------------------------
// Taxonomies + terms (the taxonomy slice, Inc 1): term CRUD + post assignment
// ---------------------------------------------------------------------------

/// Seed a taxonomy row (the migrate tool's shape). Returns the new id.
async fn seed_taxonomy(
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
async fn seed_term(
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

/// Seed a Page row DIRECTLY (bypassing the admin handlers and their guards) — for
/// grandfathering/legacy-state tests that need a row the current guards would
/// refuse to create. Mirrors the create handler's scalar fields.
async fn seed_page(store: &Arc<dyn RhypeStore>, slug: &str, path: &str) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("uuid".to_owned(), Value::String(format!("uuid-{slug}")));
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("path".to_owned(), Value::String(path.to_owned()));
    f.insert("title".to_owned(), Value::String(format!("Page {slug}")));
    f.insert(
        "status".to_owned(),
        Value::String(Status::Draft.as_str().to_owned()),
    );
    f.insert("block_tree".to_owned(), Value::Json(one_paragraph("body")));
    f.insert("plaintext".to_owned(), Value::String("body".to_owned()));
    f.insert("menu_order".to_owned(), Value::I32(0));
    f.insert("template".to_owned(), Value::String(String::new()));
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    f.insert("updated_at".to_owned(), Value::DateTime(now_millis()));
    store
        .create(&TypeName::from("Page"), f)
        .await
        .expect("seed page")
}

/// Log a seeded user in and return the ready-to-send `Cookie` header value.
async fn login_cookie(state: &AppState, slug: &str) -> String {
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

#[tokio::test]
async fn term_crud_hierarchy_per_sibling_uniqueness_and_promote_on_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let cookie = login_cookie(&state, "ed").await;

    // Create a root, a child, and a grandchild.
    let (st, fiction) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({"taxonomy": "category", "name": "Fiction"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create root: {fiction}");
    let fiction_id = fiction["id"].as_u64().unwrap();
    let (st, child) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({
            "taxonomy": "category", "name": "Space Opera", "parent": fiction_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create child: {child}");
    let child_id = child["id"].as_u64().unwrap();

    // Per-SIBLING uniqueness (the WP model): the same slug under the SAME parent
    // is a 409, but under a DIFFERENT parent it is legal.
    let (st, dup) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({
            "taxonomy": "category", "name": "Space Opera", "parent": fiction_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "duplicate sibling slug: {dup}");
    let (st, cousin) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({"taxonomy": "category", "name": "Space Opera"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "same slug under a different parent (root) is legal: {cousin}"
    );

    // The flat-with-depth list: name-asc DFS — Fiction(0) → Space Opera(1), then
    // the root-level Space Opera(0).
    let (st, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=category",
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rows = list["terms"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["name"], "Fiction");
    assert_eq!(rows[0]["depth"], 0);
    assert_eq!(rows[1]["id"].as_u64().unwrap(), child_id);
    assert_eq!(rows[1]["depth"], 1, "child indents under its parent");
    assert_eq!(rows[2]["depth"], 0);

    // A cycle is rejected: re-parenting the root under its own child.
    let (st, cyc) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{fiction_id}"),
        &cookie,
        Some(serde_json::json!({"name": "Fiction", "parent": child_id})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "cycle: {cyc}");

    // Deleting the parent would re-home its child `space-opera` NEXT TO the root
    // `space-opera` — a per-sibling collision the delete must refuse (it must not
    // be the one mutation that can break the invariant every other mutation
    // enforces), naming the offending child.
    let cousin_id = cousin["id"].as_u64().unwrap();
    let (st, refused) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{fiction_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "delete would promote a colliding child: {refused}"
    );
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("space-opera"),
        "the 409 names the offending child: {refused}"
    );

    // Clear the collision (drop the root cousin), then the delete goes through and
    // the child is promoted to a root.
    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{cousin_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "leaf delete is unguarded");
    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{fiction_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=category",
        &cookie,
        None,
    )
    .await;
    let rows = list["terms"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "child survives its parent's deletion");
    assert!(
        rows.iter()
            .all(|r| r["depth"] == 0 && r["parent"].is_null()),
        "a deleted ROOT's child is promoted to a root: {list}"
    );
}

#[tokio::test]
async fn term_delete_reparents_children_to_the_grandparent() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let cookie = login_cookie(&state, "ed").await;

    // Alpha → Beta → Gamma.
    let mut ids = Vec::new();
    let mut parent: Option<u64> = None;
    for name in ["Alpha", "Beta", "Gamma"] {
        let mut body = serde_json::json!({"taxonomy": "category", "name": name});
        if let Some(p) = parent {
            body["parent"] = serde_json::json!(p);
        }
        let (st, t) = do_json(&state, "POST", "/admin/api/terms", &cookie, Some(body)).await;
        assert_eq!(st, StatusCode::OK, "create {name}: {t}");
        let id = t["id"].as_u64().unwrap();
        ids.push(id);
        parent = Some(id);
    }
    let (alpha, beta, gamma) = (ids[0], ids[1], ids[2]);

    // Deleting the MIDDLE term re-homes its child to the deleted term's own parent
    // (WP's wp_delete_term), not to the root.
    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{beta}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=category",
        &cookie,
        None,
    )
    .await;
    let rows = list["terms"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{list}");
    let gamma_row = rows
        .iter()
        .find(|r| r["id"].as_u64() == Some(gamma))
        .expect("gamma survives");
    assert_eq!(
        gamma_row["parent"].as_u64(),
        Some(alpha),
        "the orphaned grandchild is re-homed under its GRANDPARENT: {list}"
    );
    assert_eq!(gamma_row["depth"], 1, "{list}");
}

#[tokio::test]
async fn term_write_gates_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;

    // An Author (no ManageTerms) may READ the vocabulary but not WRITE terms.
    let ann = login_cookie(&state, "ann").await;
    let (st, _) = do_json(&state, "GET", "/admin/api/taxonomies", &ann, None).await;
    assert_eq!(st, StatusCode::OK, "vocabulary readable by content editors");
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ann,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Nope"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "term create is ManageTerms-only");

    let ed = login_cookie(&state, "ed").await;
    // Reserved slugs (the pagination/feed URL grammar).
    for reserved in ["page", "feed"] {
        let (st, body) = do_json(
            &state,
            "POST",
            "/admin/api/terms",
            &ed,
            Some(serde_json::json!({"taxonomy": "tag", "name": reserved})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "reserved {reserved:?}: {body}");
    }
    // A parent in a FLAT taxonomy is rejected.
    let (st, tag_a) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Giveaway"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({
            "taxonomy": "tag", "name": "Child", "parent": tag_a["id"].as_u64().unwrap()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "flat-taxonomy parent: {body}");
    // A parent from ANOTHER taxonomy is rejected (it isn't a member of this one).
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({
            "taxonomy": "category", "name": "Crossed", "parent": tag_a["id"].as_u64().unwrap()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "cross-taxonomy parent: {body}");
    // An unknown taxonomy key is a 404.
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "genre", "name": "X"})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn post_save_reconciles_terms_and_absent_field_leaves_them_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_taxonomy(&store, "category", true, true).await;
    let post = seed_post(&store, "reviewed", Status::Draft).await;
    set_author(&store, post, ann).await;
    let ed_store = &store;
    seed_user(ed_store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;
    let (_, t1) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "Fiction"})),
    )
    .await;
    let (_, t2) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "Reviews"})),
    )
    .await;
    let (t1, t2) = (t1["id"].as_u64().unwrap(), t2["id"].as_u64().unwrap());

    // The AUTHOR assigns both terms to their own post (no ManageTerms needed).
    let ann_cookie = login_cookie(&state, "ann").await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "reviewed",
            serde_json::json!({"terms": [t1, t2]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "assign: {body}");
    let mut got: Vec<u64> = body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_u64().unwrap())
        .collect();
    got.sort_unstable();
    assert_eq!(got, vec![t1.min(t2), t1.max(t2)]);

    // A save WITHOUT the terms field leaves the membership untouched (the
    // Option<Vec> contract — an absent field must never clear).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body("reviewed", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        body["terms"].as_array().unwrap().len(),
        2,
        "absent terms field must not strip the membership: {body}"
    );

    // A save with a SUBSET unlinks the removed term (set-reconcile)…
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "reviewed",
            serde_json::json!({"terms": [t2]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let kept: Vec<u64> = body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_u64().unwrap())
        .collect();
    assert_eq!(kept, vec![t2], "set-reconcile drops the removed term");

    // …and an explicit empty set clears.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body("reviewed", serde_json::json!({"terms": []}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body["terms"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn post_terms_validation_rejects_foreign_ids_and_enforces_the_multiple_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    // A NON-multiple taxonomy (one term per post) + the regular tag taxonomy.
    seed_taxonomy(&store, "series", true, false).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let post = seed_post(&store, "mine", Status::Draft).await;
    set_author(&store, post, ann).await;
    let ed = login_cookie(&state, "ed").await;
    let (_, s1) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "series", "name": "Riverbend"})),
    )
    .await;
    let (_, s2) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "series", "name": "Other"})),
    )
    .await;
    let (_, tag) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Giveaway"})),
    )
    .await;
    let (s1, s2, tag) = (
        s1["id"].as_u64().unwrap(),
        s2["id"].as_u64().unwrap(),
        tag["id"].as_u64().unwrap(),
    );

    let ann_cookie = login_cookie(&state, "ann").await;
    // A nonexistent term id is a 400 (not a silent skip, not a 404).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [999_999u64]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "bogus id: {body}");
    // A FOREIGN ObjectId (a User, not a Term) is a 400 — the type assert.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [ann.0]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "foreign id: {body}");
    // Two terms of a non-multiple taxonomy → 400; but one series + one tag is fine
    // (the cap is PER-taxonomy — Post.terms is one shared edge).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [s1, s2]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "multiple=false cap: {body}");
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "mine",
            serde_json::json!({"terms": [s1, tag]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "per-taxonomy cap, not global: {body}");

    // No mutation happened on the rejected saves: the membership is exactly {s1, tag}.
    let (_, detail) = do_get(&state, &ann_cookie, post.0).await;
    assert_eq!(detail["terms"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn inline_new_tags_create_then_reuse_and_reject_hierarchical() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let post = seed_post(&store, "tagged", Status::Draft).await;
    set_author(&store, post, ann).await;
    let ann_cookie = login_cookie(&state, "ann").await;

    // An AUTHOR mints a new tag inline on their own post — no ManageTerms.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Space Opera"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "inline tag: {body}");
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1);
    assert_eq!(terms[0]["slug"], "space-opera");
    assert_eq!(terms[0]["taxonomy"], "tag");
    let tag_id = terms[0]["id"].as_u64().unwrap();

    // The same name again REUSES the existing term (WP-style, by derived slug) —
    // additive on top of the current membership, and no duplicate Term row.
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Space  Opera!"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1, "reuse, not a duplicate: {body}");
    assert_eq!(terms[0]["id"].as_u64().unwrap(), tag_id);

    // Inline creation NEVER mints into a hierarchical taxonomy (categories go
    // through the ManageTerms endpoint).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "category", "name": "Sneaky"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "tags-only: {body}");

    // A CONTRIBUTOR can tag their own draft too (assignment rides the edit gate).
    let cid = seed_user(&store, "con", "hunter2hunter2", "contributor").await;
    let draft = seed_post(&store, "contrib-draft", Status::Draft).await;
    set_author(&store, draft, cid).await;
    let con_cookie = login_cookie(&state, "con").await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", draft.0),
        &con_cookie,
        Some(post_save_body(
            "contrib-draft",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Fresh"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "contributor tags own draft: {body}");

    // …but NOT someone else's post (the ownership gate masks it as 404 before any
    // term work runs).
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &con_cookie,
        Some(post_save_body(
            "tagged",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Hijack"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reserved_root_slugs_and_archive_path_collisions_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let ed = login_cookie(&state, "ed").await;

    // Top-level content can't occupy the pagination/feed URL bases.
    for reserved in ["page", "feed"] {
        let (st, body) = do_create(
            &state,
            &ed,
            serde_json::json!({
                "title": "X", "slug": reserved, "block_tree": one_paragraph("x"),
            }),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "post slug {reserved:?}: {body}"
        );
        let (st, body) = do_json(
            &state,
            "POST",
            "/admin/api/pages",
            &ed,
            Some(serde_json::json!({
                "title": "X", "slug": reserved, "block_tree": one_paragraph("x"),
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "root page {reserved:?}: {body}"
        );
    }

    // A term whose computed archive path collides with an existing Page path is a
    // 409 — the archive would silently shadow the page.
    let (st, page) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Category landing", "slug": "category",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed parent page: {page}");
    let (st, news) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "parent": page["id"].as_u64().unwrap(),
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed nested page: {news}");
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "News"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "term archive path category/news collides with the page: {body}"
    );
}

#[tokio::test]
async fn inline_tag_archive_collision_fails_before_any_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    // A Page occupying the would-be archive path `tag/news` (root `tag` is legal —
    // only the full chain path is an archive; the bare base is not).
    let (st, root) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Tag landing", "slug": "tag", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "root page `tag`: {root}");
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "parent": root["id"].as_u64().unwrap(),
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let post = seed_post(&store, "torn", Status::Draft).await;
    let a = seed_media(&store, "media-a").await;
    let b = seed_media(&store, "media-b").await;
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "torn",
            serde_json::json!({"featured_media": a.0}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Featured B + a colliding inline tag in ONE save: the collision must 409 at
    // PLAN time, before ANY mutation — deferred into the mutation window it would
    // tear the save (featured B persisted, scalars not, no settling event: the
    // baked envelope silently diverges from the store).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "torn",
            serde_json::json!({
                "featured_media": b.0,
                "new_terms": [{"taxonomy": "tag", "name": "News"}],
            }),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "inline tag archive clash: {body}");

    let (_, detail) = do_json(
        &state,
        "GET",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        None,
    )
    .await;
    assert_eq!(
        detail["featured_media"]["id"], a.0,
        "the rejected save must not have persisted ANY of its mutations: {detail}"
    );
    assert_eq!(
        detail["terms"].as_array().map(Vec::len),
        Some(0),
        "no term was assigned: {detail}"
    );
}

#[tokio::test]
async fn page_cannot_land_on_a_term_archive_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let ed = login_cookie(&state, "ed").await;

    let (st, term) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "News"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "seed term: {term}");

    // The bare taxonomy base is NOT an archive path — a root page `category` is legal.
    let (st, root) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Category landing", "slug": "category",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "bare base page: {root}");
    let root_id = root["id"].as_u64().unwrap();

    // The REVERSE archive guard: a page landing on `category/news` (the term's
    // archive path) must 409 — same collision the term side refuses in the other
    // creation order.
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "parent": root_id,
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "page onto term archive: {body}");

    // Same guard on the MOVE path: a root page `news` is fine, re-parenting it
    // under `category` is not.
    let (st, page) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "root page `news`: {page}");
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{}", page["id"].as_u64().unwrap()),
        &ed,
        Some(serde_json::json!({
            "title": "News", "slug": "news", "status": "draft", "parent": root_id,
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "re-parent onto term archive: {body}"
    );
}

#[tokio::test]
async fn reserved_slugs_are_grandfathered_for_edit_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;

    // A post grandfathered at the (now reserved) slug `page`: editing in place
    // must keep working — the reservation must not brick pre-existing content.
    let post = seed_post(&store, "page", Status::Draft).await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("page", serde_json::json!({}))),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "edit-in-place at a reserved slug: {body}"
    );
    // Moving INTO (another) reserved base is still refused…
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("feed", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "moving INTO reserved is a 400");
    // …and moving OUT is fine.
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body("regular", serde_json::json!({}))),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // Same for a page grandfathered at root `feed` — its own edits keep working
    // (the root segment doesn't change)…
    let page = seed_page(&store, "feed", "feed").await;
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/pages/{}", page.0),
        &ed,
        Some(serde_json::json!({
            "title": "Edited", "slug": "feed", "status": "draft",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "page edit-in-place at reserved root: {body}"
    );
    // …but NEW content under the grandfathered root stays refused (grandfathering
    // covers existing rows only, never grows the occupied namespace).
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &ed,
        Some(serde_json::json!({
            "title": "Child", "slug": "child", "parent": page.0,
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "no new children under a reserved root"
    );
}

#[tokio::test]
async fn term_edit_survives_a_squatting_page_and_slug_case_is_normalized() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    let (st, term) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "category", "name": "News"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let term_id = term["id"].as_u64().unwrap();

    // A page squatting the term's archive path (seeded DIRECTLY — both live guards
    // refuse this state now, but legacy/corrupt data can still hold it).
    seed_page(&store, "news", "category/news").await;

    // A name-only edit keeps (slug, parent) — the archive path doesn't move, so
    // the collision guard must NOT re-check it (or the squatter would permanently
    // brick ordinary edits of this term).
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{term_id}"),
        &ed,
        Some(serde_json::json!({"name": "Newsier"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "name-only edit under a squatter: {body}"
    );
    // Moving AWAY from the squatted path is fine; moving BACK onto it is a 409.
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{term_id}"),
        &ed,
        Some(serde_json::json!({"name": "Newsier", "slug": "updates"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{term_id}"),
        &ed,
        Some(serde_json::json!({"name": "Newsier", "slug": "news"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "moving back onto the squatted path"
    );

    // Explicit slugs are case-normalized (WP sanitize_title): `Rust` mints `rust`,
    // and the inline tag path REUSES it instead of creating a lowercase twin.
    let (st, rust) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Rust", "slug": "Rust"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rust["slug"], "rust", "explicit slug lowercased: {rust}");
    let rust_id = rust["id"].as_u64().unwrap();
    // The reserved set can't be dodged by case either.
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Paged", "slug": "Page"})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "reserved slug in mixed case");

    let post = seed_post(&store, "cased", Status::Draft).await;
    let (st, saved) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "cased",
            serde_json::json!({"new_terms": [{"taxonomy": "tag", "name": "Rust"}]}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    let terms = saved["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 1, "reused, not duplicated: {saved}");
    assert_eq!(terms[0]["id"].as_u64(), Some(rust_id), "{saved}");
}

#[tokio::test]
async fn term_list_counts_are_published_only_and_direct() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;
    let (_, t) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Counted"})),
    )
    .await;
    let t = t["id"].as_u64().unwrap();

    // One PUBLISHED post + one DRAFT post, both holding the term.
    let pub_post = seed_post(&store, "pub", Status::Published).await;
    let draft_post = seed_post(&store, "dra", Status::Draft).await;
    for p in [pub_post, draft_post] {
        set_author(&store, p, ann).await;
    }
    let ann_cookie = login_cookie(&state, "ann").await;
    for (slug, id) in [("pub", pub_post), ("dra", draft_post)] {
        let mut body = post_save_body(slug, serde_json::json!({"terms": [t]}));
        if slug == "pub" {
            body["status"] = serde_json::json!("published");
        }
        let (st, b) = do_json(
            &state,
            "PUT",
            &format!("/admin/api/posts/{}", id.0),
            &ann_cookie,
            Some(body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "assign {slug}: {b}");
    }

    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(
        list["terms"].as_array().unwrap()[0]["count"],
        1,
        "count is published-only (the draft doesn't leak): {list}"
    );
}

/// B2(c): `?counts=0` skips the count derivation entirely — a real term that DOES
/// have a published post keeps its response shape but the count field itself reads
/// 0, proving the cheap path took over rather than merely happening to compute 0.
/// (No store-scan-counting instrumentation exists on the real `EmbeddedStore` test
/// backend — see the `?counts=0` doc comment's own note — so this is the externally
/// observable half of the contract the task's own fallback sanctions: the response
/// shape changes with the mode, not just its cost.)
#[tokio::test]
async fn term_list_counts_zero_mode_skips_the_derivation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;
    let (_, t) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Counted"})),
    )
    .await;
    let t = t["id"].as_u64().unwrap();

    let post = seed_post(&store, "pub", Status::Published).await;
    set_author(&store, post, ann).await;
    let ann_cookie = login_cookie(&state, "ann").await;
    let mut body = post_save_body("pub", serde_json::json!({"terms": [t]}));
    body["status"] = serde_json::json!("published");
    let (st, b) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b}");

    // The default (no `counts` param) path: a real, non-zero count.
    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(list["terms"].as_array().unwrap()[0]["count"], 1, "{list}");

    // `?counts=0`: the SAME real assignment, but the response reads 0 — the cheap
    // path never ran the get_links_many/get_many derivation at all.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&counts=0",
        &ed,
        None,
    )
    .await;
    assert_eq!(
        list["terms"].as_array().unwrap()[0]["count"],
        0,
        "counts=0 must skip the derivation entirely: {list}"
    );

    // A non-zero `counts` value is NOT "false" — only the literal `0` opts out
    // (`Option<u8>`, not `bool`: see `ListTermsQuery::counts`'s own doc comment).
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&counts=1",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap()[0]["count"], 1, "{list}");
}

/// B2(c): `q` (name-or-slug substring) + an explicit `limit` bound the response and
/// report `truncated`; an ABSENT `limit` stays unbounded (a regression guard —
/// unlike the link-candidates picker, this endpoint must never silently hide real
/// terms past a default cap: the Terms management screen and the category
/// checklist both rely on seeing everything when they don't ask for a page).
#[tokio::test]
async fn term_list_q_limit_and_truncated() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let tax_id = seed_taxonomy(&store, "tag", false, true).await;
    seed_term(&store, tax_id, "rust", "Rust", None).await;
    seed_term(&store, tax_id, "ruby", "Ruby", None).await;
    seed_term(&store, tax_id, "python", "Python", None).await;
    let ed = login_cookie(&state, "ed").await;

    // No `q`, no `limit`: everything, unbounded, `truncated: false`.
    let (st, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["terms"].as_array().unwrap().len(), 3, "{list}");
    assert_eq!(list["truncated"], false);

    // `q` substring-matches name OR slug, case-insensitively: "ru" matches Rust AND
    // Ruby, not Python.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=RU",
        &ed,
        None,
    )
    .await;
    let names: Vec<String> = list["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"Rust".to_owned()) && names.contains(&"Ruby".to_owned()));

    // An explicit `limit` bounds the (name-asc) result and sets `truncated`.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&limit=1",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["truncated"], true, "{list}");

    // A `limit` at or above the true count never reports truncation.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&limit=3",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap().len(), 3);
    assert_eq!(list["truncated"], false);
}

/// SF2 "slug-truth": `q` also matches a QUERY's OWN slugified form against the
/// stored slug, not just a plain lowercased substring — so a case/space variant
/// of an existing term's name still resolves it. Caught live: the admin tag
/// combobox's suggestion fetch for "Sea Glass" (a space) returned nothing for
/// the stored "sea-glass" (a hyphen) before this fix, even though "Sea-Glass"
/// (a hyphen) already matched via the plain substring check alone.
#[tokio::test]
async fn term_list_q_matches_a_slugified_space_or_case_variant() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let tax_id = seed_taxonomy(&store, "tag", false, true).await;
    seed_term(&store, tax_id, "sea-glass", "sea-glass", None).await;
    let ed = login_cookie(&state, "ed").await;

    // A SPACE where the stored slug has a hyphen: no plain substring match
    // exists (a space never appears in a stored slug), only the slugified
    // comparison finds it.
    let (st, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=Sea%20Glass",
        &ed,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let names: Vec<String> = list["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, vec!["sea-glass".to_owned()], "{list}");

    // A pure case variant already worked via the plain lowercased substring
    // check — stays true with the slug check ALSO present (not exclusive-or).
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=SEA-GLASS",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap().len(), 1, "{list}");

    // A query that slugifies to nothing (all symbols) must not panic — it
    // just means the slug half of the check never fires, and the plain
    // substring check (also empty here) legitimately finds nothing.
    let (st, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=%21%21%21",
        &ed,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["terms"].as_array().unwrap().len(), 0, "{list}");
}

/// SF12: a TermEditor form's `expected_rev` must match the term's CURRENT rev or
/// the whole write is refused (409) — the lost-update guard that stops a stale
/// form from silently reverting a rename/re-parent that happened elsewhere.
#[tokio::test]
async fn term_update_refuses_a_stale_expected_rev() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    let (st, created) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Fiction"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let id = created["id"].as_u64().unwrap();
    // A freshly created term's first real rev — touch_term bumps 0 -> 1.
    assert_eq!(created["rev"], 1, "{created}");

    // The list's own `rev` field agrees with what create echoed (the client's
    // OTHER seed path for a TermEditor form, opened from a list row).
    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(list["terms"].as_array().unwrap()[0]["rev"], 1, "{list}");

    // A form loaded at rev 1, saved while still at rev 1: succeeds, rev advances.
    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        &ed,
        Some(serde_json::json!({"name": "Fiction (renamed)", "expected_rev": 1})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["rev"], 2, "{updated}");

    // The SAME stale rev (1) again — as if two forms were opened concurrently and
    // the first one's save already landed: refused, 409, the term UNCHANGED.
    let (st, conflict) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        &ed,
        Some(serde_json::json!({"name": "Fiction (stale write)", "expected_rev": 1})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");
    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    let row = &list["terms"].as_array().unwrap()[0];
    assert_eq!(
        row["name"], "Fiction (renamed)",
        "a stale-rev save must NOT have applied: {list}"
    );
    assert_eq!(
        row["rev"], 2,
        "a refused write must not advance the rev: {list}"
    );

    // No `expected_rev` at all: today's last-write-wins behavior, unaffected —
    // an older/other client that doesn't send it must keep working.
    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        &ed,
        Some(serde_json::json!({"name": "Fiction (no precondition)"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["rev"], 3, "{updated}");
}

// ---------------------------------------------------------------------------
// Taxonomies: the redirect shadow-guard's WRITE-time touch point (Slice D1)
// ---------------------------------------------------------------------------

/// A page MOVE (a slug rename) never records a redirect FROM a path a live term archive
/// OWNS — the write-time half of the shadow-guard ([`an_archive_owned_path_wins_over_a_stale_redirect`]
/// in the public `tests` module covers the serve-time half). Without the guard this move would
/// normally record `/category/fiction -> /fiction-moved`.
///
/// The page/archive path collision this proves the guard against is one the CREATE-time
/// collision guard (Inc 1) already refuses through the normal admin flow (a real create at an
/// archive-owned path 409s) — so the precondition is seeded DIRECTLY via the store (this
/// file's own [`seed_page`], built exactly for "a row the current guards would refuse to
/// create"), mirroring how such a state could only ever arise from data that predates the
/// term (or an edge the create-time guard doesn't cover). The guard under test here is
/// [`upsert_redirect`](crate::admin::content_ops)'s, not the create-time one.
#[tokio::test]
async fn a_page_move_does_not_record_a_redirect_from_an_archive_owned_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // The live term archive at /category/fiction — seeded directly (bypassing the admin
    // term-create endpoint too, so neither guard can interfere with this precondition setup).
    let tax_id = seed_taxonomy(&store, "category", true, true).await;
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String("fiction".to_owned()));
    f.insert("name".to_owned(), Value::String("Fiction".to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String("Fiction".to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term_id = store
        .create(&TypeName::from("Term"), f)
        .await
        .expect("seed term");
    store
        .link(
            &Edge {
                type_name: TypeName::from("Term"),
                id: term_id,
                field: "taxonomy".to_owned(),
            },
            tax_id,
            HashMap::new(),
        )
        .await
        .expect("link term to taxonomy");

    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    // A page row DIRECTLY seeded at the colliding path (see the doc comment above).
    let page = seed_page(&store, "fiction", "category/fiction").await;

    // Move it (a slug rename) — record_move would ordinarily write a redirect FROM the old
    // (archive-owned) path.
    let (code, body) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{}", page.0),
        &cookie,
        Some(serde_json::json!({
            "title": "Page fiction",
            "slug": "fiction-moved",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "move save: {body}");
    assert_eq!(page_path(&store, page.0).await, "fiction-moved");

    let redirects = all_redirects(&store).await;
    assert!(
        !redirects
            .iter()
            .any(|(from, _)| from == "/category/fiction"),
        "a redirect must NOT be recorded from a path a live term archive owns; redirects: {redirects:?}"
    );
}

// ---------------------------------------------------------------------------
// Widgets: the split write contract (Increment 1 backend, S4)
// ---------------------------------------------------------------------------

/// Seed a `Widget` row DIRECTLY via the store (bypassing the admin API's kind
/// registry check) — the unknown-kind-row shape MF9 requires the composite GET
/// to surface, never filter.
async fn seed_widget_direct(
    store: &Arc<dyn RhypeStore>,
    area: &str,
    widget_order: i32,
    kind: &str,
    title: &str,
    config: serde_json::Value,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("area".to_owned(), Value::String(area.to_owned()));
    f.insert("widget_order".to_owned(), Value::I32(widget_order));
    f.insert("kind".to_owned(), Value::String(kind.to_owned()));
    f.insert("title".to_owned(), Value::String(title.to_owned()));
    f.insert("config".to_owned(), Value::Json(config));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    store
        .create(&TypeName::from(WIDGET_TYPE), f)
        .await
        .expect("seed widget")
}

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

#[tokio::test]
async fn widget_crud_roundtrip_and_composite_get_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "text",
        Some("My Widget"),
        Some(serde_json::json!({ "content": "hello" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["area"], "sidebar");
    assert_eq!(created["kind"], "text");
    assert_eq!(created["title"], "My Widget");
    assert_eq!(created["widget_order"], 0);
    assert_eq!(
        created["rev"], 0,
        "no settle-touch: a Widget has no relation to settle"
    );
    assert_eq!(created["config"]["content"], "hello");
    let id = created["id"].as_u64().unwrap();

    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{dto}");
    let widgets = dto["widgets"].as_array().unwrap();
    assert_eq!(widgets.len(), 1);
    assert_eq!(widgets[0]["id"].as_u64().unwrap(), id);
    assert_eq!(dto["kinds"].as_array().unwrap().len(), 12, "{dto}");

    let areas = dto["areas"].as_array().unwrap();
    let inactive = areas.iter().find(|a| a["key"] == "_inactive").unwrap();
    assert_eq!(inactive["system"], true);
    assert_eq!(inactive["declared"], false);
    assert_eq!(inactive["label"], "Inactive");
    // A widget's own area isn't theme-declared yet (Inc 1 has no
    // theme.widget_areas() seam plugged in) — surfaced as stranded, not hidden.
    let sidebar_row = areas.iter().find(|a| a["key"] == "sidebar").unwrap();
    assert_eq!(sidebar_row["declared"], false);
    assert_eq!(sidebar_row["system"], false);

    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(
            serde_json::json!({ "expected_rev": 0, "title": "Renamed", "config": { "content": "updated" } }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["title"], "Renamed");
    assert_eq!(updated["config"]["content"], "updated");
    assert_eq!(updated["rev"], 1);
    // title+config PUT never touches area/widget_order.
    assert_eq!(updated["area"], "sidebar");
    assert_eq!(updated["widget_order"], 0);

    let (st, _b) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dto["widgets"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn widget_endpoints_require_manage_widgets_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "sub", "hunter2hunter2", "subscriber").await;
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let sub_cookie = login_cookie(&state, "sub").await;
    let ed_cookie = login_cookie(&state, "ed").await;

    let (st, _b) = do_json(&state, "GET", "/admin/api/widgets", &sub_cookie, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _b) = create_widget(&state, &sub_cookie, "sidebar", "text", None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _b) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &sub_cookie,
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // The two DESTRUCTIVE per-widget routes — real widget, real body (so the
    // capability check, not a 400/404 on malformed input, is what fires).
    let (_st, created) =
        create_widget(&state, &ed_cookie, "sidebar", "text", Some("Orig"), None).await;
    let id = created["id"].as_u64().unwrap();

    let (st, _b) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &sub_cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "Hijacked", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _b) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/widgets/{id}"),
        &sub_cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Prove both were true no-ops, not just status-coded: the widget still
    // exists, unrenamed, at its original rev.
    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &ed_cookie, None).await;
    let row = dto["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"].as_u64().unwrap() == id)
        .expect("the widget still exists — DELETE was a no-op");
    assert_eq!(row["title"], "Orig", "PUT was a no-op: {dto}");
    assert_eq!(row["rev"], 0, "PUT was a no-op: {dto}");
}

#[tokio::test]
async fn widget_update_refuses_a_stale_expected_rev_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, created) =
        create_widget(&state, &cookie, "sidebar", "text", Some("Orig"), None).await;
    let id = created["id"].as_u64().unwrap();
    assert_eq!(created["rev"], 0);

    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "First edit", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["rev"], 1);

    // The SAME stale rev (0) again — refused, 409, unchanged.
    let (st, conflict) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "Stale write", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(
        row["title"], "First edit",
        "a stale-rev write must NOT have applied: {dto}"
    );
    assert_eq!(
        row["rev"], 1,
        "a refused write must not advance the rev: {dto}"
    );
}

/// PUT/DELETE `/admin/api/widgets/{id}` for an id that never existed → 404 —
/// pins the explicit get-first shape both handlers document. The PUT body is
/// well-formed (`config: {}` against the `text` kind coerces cleanly) so the
/// store `get` is actually reached and asserting 404 (never 409) also pins
/// that the existence check precedes the `expected_rev` check.
#[tokio::test]
async fn missing_widget_id_404s_on_update_and_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/999999",
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "x", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");

    let (st, body) = do_json(&state, "DELETE", "/admin/api/widgets/999999", &cookie, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn order_put_rejects_an_unknown_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [999999] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

/// The order PUT's third documented structural 400: an id listed more than
/// once ANYWHERE in the body — twice within one area, or once in each of two
/// areas (the ambiguous-destination shape) — is refused, and the refusal
/// applies nothing.
#[tokio::test]
async fn order_put_rejects_a_duplicated_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, w) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let w_id = w["id"].as_u64().unwrap();

    // Twice within one area.
    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [w_id, w_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("more than once"),
        "{body}"
    );

    // Once in each of two areas — the ambiguous-destination shape.
    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [w_id], "other": [w_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // Neither refused write applied anything.
    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(row["area"], "sidebar", "{dto}");
    assert_eq!(row["widget_order"], 0, "{dto}");
}

/// F4: two raw body keys that TRIM to the same area key must 400, not let the
/// later one silently overwrite the earlier one's list (which could strand a
/// legal move-in from an area neither raw key names).
#[tokio::test]
async fn order_put_rejects_a_post_trim_duplicate_area_key() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let (_st, b) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let a_id = a["id"].as_u64().unwrap();
    let b_id = b["id"].as_u64().unwrap();

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [a_id], " sidebar": [b_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn order_put_400s_when_a_listed_area_is_missing_a_current_member() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let (_st, b) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let a_id = a["id"].as_u64().unwrap();
    let b_id = b["id"].as_u64().unwrap();

    // Lists "sidebar" but omits `a` (currently at order 0) — as if the
    // client's view were stale. Listing `b` (not `a`) is deliberate: applying
    // this body would move `b` from order 1 to order 0, an OBSERVABLE change
    // — listing `a` instead would be a no-op even if wrongly applied (`a` is
    // already at order 0), making the "untouched" assertion below vacuous.
    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [b_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let widgets = dto["widgets"].as_array().unwrap();
    let row = |id: u64| {
        widgets
            .iter()
            .find(|w| w["id"].as_u64().unwrap() == id)
            .unwrap()
    };
    assert_eq!(
        (row(a_id)["area"].clone(), row(a_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(0)),
        "the refused write must not have moved a: {dto}"
    );
    assert_eq!(
        (row(b_id)["area"].clone(), row(b_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(1)),
        "the refused write must not have moved b: {dto}"
    );
}

/// The concurrent-admin shape: admin 2's order-PUT body is built from a view
/// that predates admin 1's concurrent create of a third widget in the SAME
/// area — refused (400), never a silent delete of the widget admin 2 never saw.
#[tokio::test]
async fn order_put_catches_a_concurrent_add_rather_than_silently_dropping_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let (_st, b) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let a_id = a["id"].as_u64().unwrap();
    let b_id = b["id"].as_u64().unwrap();

    // Admin 2's body, captured from the two-widget view — BEFORE admin 1's
    // concurrent create below.
    let stale_order_body = serde_json::json!({ "sidebar": [b_id, a_id] });

    let (_st, c) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let c_id = c["id"].as_u64().unwrap();

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(stale_order_body),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // Full untouched state, not just presence: applying the stale
    // `{"sidebar": [b_id, a_id]}` body would swap a/b's widget_order (a:0→1,
    // b:1→0) while leaving c's own (area, widget_order) alone — presence
    // checks alone can't tell a validate-before-apply refusal from a
    // fully-applied-then-400'd one, since this endpoint never deletes.
    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let widgets = dto["widgets"].as_array().unwrap();
    let row = |id: u64| {
        widgets
            .iter()
            .find(|w| w["id"].as_u64().unwrap() == id)
            .unwrap()
    };
    assert_eq!(
        (row(a_id)["area"].clone(), row(a_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(0)),
        "the refused write must not have moved a: {dto}"
    );
    assert_eq!(
        (row(b_id)["area"].clone(), row(b_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(1)),
        "the refused write must not have moved b: {dto}"
    );
    assert_eq!(
        (row(c_id)["area"].clone(), row(c_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(2)),
        "the concurrently-created widget must survive the refused stale reorder untouched: {dto}"
    );
}

#[tokio::test]
async fn order_put_moves_across_areas_atomically_and_renumbers_both() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a1) = create_widget(&state, &cookie, "a", "text", None, None).await;
    let (_st, a2) = create_widget(&state, &cookie, "a", "text", None, None).await;
    let (_st, b1) = create_widget(&state, &cookie, "b", "text", None, None).await;
    let a1_id = a1["id"].as_u64().unwrap();
    let a2_id = a2["id"].as_u64().unwrap();
    let b1_id = b1["id"].as_u64().unwrap();

    // Move a2 from "a" into "b" (ahead of b1), one body covering both areas.
    let (st, board) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "a": [a1_id], "b": [a2_id, b1_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");

    let rows = board.as_array().unwrap();
    let by_id = |id: u64| {
        rows.iter()
            .find(|w| w["id"].as_u64().unwrap() == id)
            .unwrap()
    };
    assert_eq!(by_id(a1_id)["area"], "a");
    assert_eq!(by_id(a1_id)["widget_order"], 0);
    assert_eq!(by_id(a2_id)["area"], "b");
    assert_eq!(by_id(a2_id)["widget_order"], 0);
    assert_eq!(by_id(b1_id)["area"], "b");
    assert_eq!(by_id(b1_id)["widget_order"], 1);
    assert_eq!(rows.len(), 3, "nothing lost: {board}");
}

#[tokio::test]
async fn order_put_moves_to_inactive_and_back() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, w) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let id = w["id"].as_u64().unwrap();

    let (st, board) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [], "_inactive": [id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");
    let row = board
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_u64().unwrap() == id)
        .unwrap();
    assert_eq!(row["area"], "_inactive");
    assert_eq!(row["widget_order"], 0);

    let (st, board) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "_inactive": [], "sidebar": [id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");
    let row = board
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_u64().unwrap() == id)
        .unwrap();
    assert_eq!(row["area"], "sidebar");
}

#[tokio::test]
async fn the_51st_widget_in_an_area_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    for i in 0..50 {
        let (st, body) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
        assert_eq!(st, StatusCode::OK, "widget {i}: {body}");
    }
    let (st, body) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn oversized_custom_html_is_rejected_pre_sanitize() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let huge = "a".repeat(64 * 1024 + 1);
    let (st, body) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "custom_html",
        None,
        Some(serde_json::json!({ "html": huge })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    // The MESSAGE pins which of the two caps fired: this payload is
    // size-preserved by sanitization (plain "a"s, nothing to strip or
    // entity-encode), so it ALSO exceeds the post-sanitize cap — without this
    // assertion, deleting the pre-sanitize guard entirely would still leave
    // this "_pre_sanitize"-named test green via the post-sanitize one.
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("custom HTML must be at most"),
        "{body}"
    );
}

#[tokio::test]
async fn custom_html_that_expands_past_the_cap_after_sanitizing_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    // Bare `&` entity-encodes to `&amp;` on sanitize (a 5x expansion), so this
    // stays under the 64 KiB PRE-sanitize cap but crosses it AFTER — exactly the
    // "sanitization can expand via entity-encoding" hazard MF17 calls out.
    let raw = "&".repeat(20_000); // 20 KB raw -> up to 100 KB sanitized
    let (st, body) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "custom_html",
        None,
        Some(serde_json::json!({ "html": raw })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    // Symmetric with the pre-sanitize test's message pin — self-verifying
    // that THIS test's intent (the post-sanitize guard) is what actually
    // fired, even though 20,000 raw bytes can never trip the pre-cap anyway.
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("sanitized HTML exceeds"),
        "{body}"
    );
}

#[tokio::test]
async fn custom_html_sanitizer_strips_a_script_and_the_response_matches_the_store() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "custom_html",
        None,
        Some(serde_json::json!({ "html": "<p>hi</p><script>alert(1)</script>" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let html = created["config"]["html"].as_str().unwrap();
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("<p>hi</p>"), "{html}");

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(
        row["config"]["html"], created["config"]["html"],
        "the stored row must match the create response exactly"
    );
}

#[tokio::test]
async fn an_unknown_kind_row_is_returned_not_filtered_and_only_deletable() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let id = seed_widget_direct(
        &store,
        "sidebar",
        0,
        "some_future_kind",
        "Mystery",
        serde_json::json!({ "whatever": "stays intact" }),
    )
    .await;

    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{dto}");
    let row = dto["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"].as_u64().unwrap() == id.0)
        .expect("an unknown-kind row is present, never filtered out");
    assert_eq!(row["kind"], "some_future_kind");
    assert_eq!(row["config"]["whatever"], "stays intact");

    // It cannot be edited...
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{}", id.0),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "Y", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // ...but it CAN always be deleted.
    let (st, _b) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/widgets/{}", id.0),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn area_key_hygiene_is_enforced_on_create() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let too_long = "a".repeat(101);
    for bad in ["", "   ", too_long.as_str(), "café", "_other"] {
        let (st, body) = create_widget(&state, &cookie, bad, "text", None, None).await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "area {bad:?} should be rejected: {body}"
        );
    }
    // `_inactive` is the ONE accepted `_`-prefixed key.
    let (st, body) = create_widget(&state, &cookie, "_inactive", "text", None, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn create_rejects_a_kind_outside_the_registry() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, body) = create_widget(&state, &cookie, "sidebar", "not_a_real_kind", None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn title_over_the_length_cap_is_rejected_on_create_and_update() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let long_title = "x".repeat(201);
    let (st, body) =
        create_widget(&state, &cookie, "sidebar", "text", Some(&long_title), None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    let (_st, created) = create_widget(&state, &cookie, "sidebar", "text", Some("ok"), None).await;
    let id = created["id"].as_u64().unwrap();
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": long_title, "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

/// pages/search/meta declare EMPTY schemas — document-replace over an empty
/// schema must yield an empty stored config and accept an absent OR an explicit
/// empty submitted config without error (never a coerce/validation failure).
#[tokio::test]
async fn empty_schema_kinds_accept_absent_or_empty_config() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    for kind in ["pages", "search", "meta"] {
        let (st, created) = create_widget(&state, &cookie, "sidebar", kind, None, None).await;
        assert_eq!(st, StatusCode::OK, "{kind} (absent config): {created}");
        assert_eq!(created["config"], serde_json::json!({}), "{kind}");

        let (st, created2) = create_widget(
            &state,
            &cookie,
            "sidebar",
            kind,
            None,
            Some(serde_json::json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{kind} (empty config): {created2}");
        assert_eq!(created2["config"], serde_json::json!({}), "{kind}");
    }
}

/// MF11's document-replace contract (F2): stored config := schema defaults
/// OVERLAID WITH the coerced submission — never `coerce_values`' bare merge
/// output, which leaves an absent key at its stored/default value and an
/// unknown key untouched. A partial submission to a MULTI-field kind
/// (`recent_posts`) is the shape that distinguishes the two: replace fills the
/// un-submitted `show_date` in from the schema default; a bare merge would
/// leave it simply absent from the map.
#[tokio::test]
async fn create_document_replaces_a_partial_config_with_defaults_filled_in() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "recent_posts",
        None,
        Some(serde_json::json!({ "count": 9 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(
        created["config"],
        serde_json::json!({ "count": 9, "show_date": false }),
        "the un-submitted show_date must be filled in from the schema default"
    );

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(
        row["config"],
        serde_json::json!({ "count": 9, "show_date": false }),
        "the STORED row must match the create response exactly: {dto}"
    );
}

/// An absent `config` on create (no body key at all) coerces against an EMPTY
/// submitted map, so the stored config is exactly the schema defaults.
#[tokio::test]
async fn create_with_absent_config_stores_exactly_the_schema_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["config"], serde_json::json!({ "content": "" }));
}

/// A GHOST key (one the schema doesn't declare) in the submission must be
/// dropped, never persisted — `coerce_values` already ignores unknown keys,
/// but this pins it through the FULL document-replace path with full-object
/// equality (not a per-key `contains`, which a stray extra key would still
/// pass).
#[tokio::test]
async fn create_drops_a_ghost_key_not_declared_by_the_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "text",
        None,
        Some(serde_json::json!({ "content": "x", "ghost": "y" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(
        created["config"],
        serde_json::json!({ "content": "x" }),
        "a key the schema doesn't declare must not survive — full-object equality, \
         not a per-key contains"
    );
}

/// PUT's config is a document-REPLACE, not a merge: overwriting a widget that
/// currently stores `{"content": "hello"}` with `config: {}` must clear
/// `content` back to its schema default, never preserve the old value.
#[tokio::test]
async fn update_document_replaces_config_rather_than_merging() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "text",
        None,
        Some(serde_json::json!({ "content": "hello" })),
    )
    .await;
    let id = created["id"].as_u64().unwrap();
    assert_eq!(created["config"], serde_json::json!({ "content": "hello" }));

    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(
        updated["config"],
        serde_json::json!({ "content": "" }),
        "an empty config PUT must REPLACE the stored content, not merge over it (leaving \
         \"hello\")"
    );
}

/// MF4's admin half end-to-end: the `nav_menu` kind's `EntityRef("menu")` option
/// list is available even with ZERO nav_menu widgets yet (schema-derived, not
/// row-derived), and a widget referencing a menu round-trips through create.
#[tokio::test]
async fn composite_get_refs_expose_menu_options_for_nav_menu_kind() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String("primary".to_owned()));
    f.insert("name".to_owned(), Value::String("Primary".to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let menu_id = store
        .create(&TypeName::from(ferropress_core::MENU_TYPE), f)
        .await
        .unwrap()
        .0;

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let options = dto["refs"]["entity_options"]["menu"]
        .as_array()
        .expect("menu options are present with zero nav_menu widgets");
    assert!(
        options.iter().any(|o| o["id"].as_u64() == Some(menu_id)),
        "{dto}"
    );

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "nav_menu",
        None,
        Some(serde_json::json!({ "menu": menu_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["config"]["menu"].as_u64(), Some(menu_id));
}

/// The row-derived MediaPicker half of the refs sidecar: an `image` widget's
/// stored `media` id resolves into `refs.media` as `{id, url}` (the Inc-3
/// SPA's thumbnail source); a DANGLING media id (never seeded / since
/// deleted) is simply ABSENT from `refs.media` rather than erroring.
#[tokio::test]
async fn composite_get_refs_expose_media_for_image_kind_and_omit_a_dangling_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let media_id = seed_media(&store, "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90")
        .await
        .0;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        None,
        Some(serde_json::json!({ "media": media_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");

    // A SECOND image widget referencing a media id that was never seeded.
    let dangling_id: u64 = 999999;
    let (st, _b) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        None,
        Some(serde_json::json!({ "media": dangling_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let media_refs = &dto["refs"]["media"];
    let entry = &media_refs[media_id.to_string()];
    assert_eq!(entry["id"].as_u64(), Some(media_id), "{dto}");
    assert_eq!(
        entry["url"].as_str(),
        Some("/media/018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90"),
        "{dto}"
    );
    assert!(
        media_refs.get(dangling_id.to_string()).is_none(),
        "a dangling media id must be ABSENT from refs.media, not erroring: {dto}"
    );
}
