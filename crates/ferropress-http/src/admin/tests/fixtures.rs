//! Shared fixtures: seeded users, posts and media, and the per-area helpers (pages,
//! menus, plugin settings, widgets) several test modules build on.

use super::*;

pub(crate) fn one_paragraph(text: &str) -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000TEST".to_owned(),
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
pub(crate) async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str, status: Status) -> ObjectId {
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
pub(super) async fn seed_media(store: &Arc<dyn RhypeStore>, uuid: &str) -> ObjectId {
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

/// Count a menu detail's items that target the given Page id (via GET /menus/{id}).
pub(super) async fn page_items_in_menu(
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

/// Link `user_id` as the `author` of `post_id`. Posts made by `seed_post` are born
/// null-author (like a CLI-seeded row); give one an author to exercise ownership.
pub(super) async fn set_author(store: &Arc<dyn RhypeStore>, post_id: ObjectId, user_id: ObjectId) {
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

pub(super) async fn do_put_plugin_settings(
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

/// Create a page via the API; return its id (panics on non-200 with the body).
pub(super) async fn create_page(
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
pub(super) async fn page_path(store: &Arc<dyn RhypeStore>, id: u64) -> String {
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
pub(super) async fn all_redirects(store: &Arc<dyn RhypeStore>) -> Vec<(String, String)> {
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

/// A full, valid post-save body (the PUT requires every scalar); `extra` merges
/// additional keys (e.g. `terms` / `new_terms`) on top.
pub(super) fn post_save_body(slug: &str, extra: serde_json::Value) -> serde_json::Value {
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

/// `POST /admin/api/widgets` through the real API.
pub(super) async fn create_widget(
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
