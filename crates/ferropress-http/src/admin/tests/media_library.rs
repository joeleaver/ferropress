//! The media library routes: the paged, filtered list; one item's detail with
//! every place it is used; the alt-text edit; and delete, which is refused while
//! the media is still used. Each route's auth gates (no session, too low a role,
//! another author's upload) are checked too.

use ferropress_core::ports::BlobKey;

use super::media::{multipart_image, tiny_png};
use super::*;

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

/// Log `slug` in (every user here has the same password) and return the cookie pair.
async fn cookie_for(state: &AppState, slug: &str) -> String {
    let (status, cookie, body) = do_login(state, slug, "passwordpassword").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    session_pair(&cookie.expect("login sets a cookie"))
}

/// The ids of a list response's `items`, in order.
fn item_ids(body: &serde_json::Value) -> Vec<u64> {
    body["items"]
        .as_array()
        .unwrap_or_else(|| panic!("a page has items: {body}"))
        .iter()
        .map(|m| m["id"].as_u64().unwrap())
        .collect()
}

/// Seed media `uuid` uploaded at `created_at` (epoch ms) with `filename` and `alt`.
async fn seed_media_at(
    store: &Arc<dyn RhypeStore>,
    uuid: &str,
    created_at: i64,
    filename: &str,
    alt: &str,
) -> ObjectId {
    let id = seed_media(store, uuid).await;
    let mut patch: FieldMap = HashMap::new();
    patch.insert("created_at".to_owned(), Value::DateTime(created_at));
    patch.insert("filename".to_owned(), Value::String(filename.to_owned()));
    patch.insert("alt_text".to_owned(), Value::String(alt.to_owned()));
    store
        .update(&TypeName::from(MEDIA_TYPE), id, patch)
        .await
        .expect("stamp media");
    id
}

/// Upload `tiny_png` through the real route; return (media id, uuid).
async fn upload(state: &AppState, cookie: &str, filename: &str, alt: &str) -> (u64, String) {
    let (ct, body) = multipart_image(filename, "image/png", &tiny_png(), alt);
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = to_json(resp).await;
    let url = json["url"].as_str().unwrap().to_owned();
    let uuid = url.trim_start_matches("/media/").to_owned();
    (json["id"].as_u64().unwrap(), uuid)
}

/// A block tree holding one image block for `uuid`, nested in a list item so the
/// usage scan must recurse to find it.
fn tree_with_nested_image(uuid: &str) -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000LIST".to_owned(),
        kind: BlockKind::List { ordered: false },
        children: vec![Block {
            uid: "01J0000000000000000000IMGE".to_owned(),
            kind: BlockKind::Image {
                media: uuid.to_owned(),
                alt: "inline".to_owned(),
            },
            children: Vec::new(),
        }],
    }])
    .to_json_value()
    .expect("tree json")
}

/// Point `type_name` row `id`'s `field` at `target` (a to-one link).
async fn link(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
    field: &str,
    target: ObjectId,
) {
    let edge = Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    };
    store
        .link(&edge, target, FieldMap::new())
        .await
        .expect("link");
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

    let cookie_a = cookie_for(&state, "aya").await;
    let (status, body) = do_json(&state, "GET", "/admin/api/media", &cookie_a, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        item_ids(&body),
        vec![media_a.0],
        "an author sees only their own media"
    );
    assert_eq!(body["total"], 1, "{body}");

    let cookie_e = cookie_for(&state, "edi").await;
    let (status, body) = do_json(&state, "GET", "/admin/api/media", &cookie_e, None).await;
    assert_eq!(status, StatusCode::OK);
    let mut ids = item_ids(&body);
    ids.sort_unstable();
    let mut want = vec![media_a.0, media_b.0];
    want.sort_unstable();
    assert_eq!(ids, want, "an editor sees the whole media library");
}

/// Pages walk the library newest first with a stable total; a page past the end is
/// empty; out-of-range paging parameters are a 400.
#[tokio::test]
async fn media_list_pages_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "edi", "passwordpassword", "editor").await;
    let cookie = cookie_for(&state, "edi").await;

    let mut by_age = Vec::new(); // oldest first
    for i in 0..5 {
        let id = seed_media_at(
            &store,
            &format!("m{i}"),
            1_000 + i,
            &format!("m{i}.png"),
            "",
        )
        .await;
        by_age.push(id.0);
    }
    let newest: Vec<u64> = by_age.iter().rev().copied().collect();

    let page = |n: usize| format!("/admin/api/media?page={n}&per_page=2");
    let (_, p1) = do_json(&state, "GET", &page(1), &cookie, None).await;
    let (_, p2) = do_json(&state, "GET", &page(2), &cookie, None).await;
    let (_, p3) = do_json(&state, "GET", &page(3), &cookie, None).await;
    let (st4, p4) = do_json(&state, "GET", &page(4), &cookie, None).await;
    assert_eq!(item_ids(&p1), newest[0..2]);
    assert_eq!(item_ids(&p2), newest[2..4]);
    assert_eq!(item_ids(&p3), newest[4..5]);
    assert_eq!(st4, StatusCode::OK);
    assert!(item_ids(&p4).is_empty(), "past the end is empty: {p4}");
    for p in [&p1, &p2, &p3, &p4] {
        assert_eq!(p["total"], 5, "{p}");
        assert_eq!(p["per_page"], 2, "{p}");
    }
    assert_eq!(p2["page"], 2);

    for bad in ["page=0", "per_page=0", "per_page=101"] {
        let (st, body) = do_json(
            &state,
            "GET",
            &format!("/admin/api/media?{bad}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}: {body}");
    }
    // The default page size holds all five.
    let (_, all) = do_json(&state, "GET", "/admin/api/media", &cookie, None).await;
    assert_eq!(item_ids(&all), newest);
    assert_eq!(all["per_page"], 40);
}

/// `q` filters on filename OR alt text, case-insensitively, and `total` counts
/// only the matches.
#[tokio::test]
async fn media_list_filters_on_filename_and_alt() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "edi", "passwordpassword", "editor").await;
    let cookie = cookie_for(&state, "edi").await;

    let sunset = seed_media_at(&store, "s1", 3, "Sunset-Beach.png", "").await;
    let cat = seed_media_at(&store, "c1", 2, "IMG_0001.png", "A ginger CAT asleep").await;
    seed_media_at(&store, "d1", 1, "diagram.png", "boxes and arrows").await;

    let (_, body) = do_json(&state, "GET", "/admin/api/media?q=sunset", &cookie, None).await;
    assert_eq!(item_ids(&body), vec![sunset.0]);
    assert_eq!(body["total"], 1);
    let (_, body) = do_json(&state, "GET", "/admin/api/media?q=%20Cat%20", &cookie, None).await;
    assert_eq!(
        item_ids(&body),
        vec![cat.0],
        "alt matches, trimmed, any case"
    );
    let (_, body) = do_json(&state, "GET", "/admin/api/media?q=nothing", &cookie, None).await;
    assert!(item_ids(&body).is_empty());
    assert_eq!(body["total"], 0);
}

/// The detail names every kind of use: a post's featured image, an image nested
/// in a page's body, a user's avatar, the site logo, and an image widget. Unused
/// media has an empty list; the summary fields and uploader come through.
#[tokio::test]
async fn media_detail_lists_every_use() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let admin = seed_user(&store, "ada", "passwordpassword", "administrator").await;
    let cookie = cookie_for(&state, "ada").await;

    let (id, uuid) = upload(&state, &cookie, "photo.png", "a photo").await;
    let (unused, _) = upload(&state, &cookie, "spare.png", "").await;

    let (st, d) = do_json(
        &state,
        "GET",
        &format!("/admin/api/media/{unused}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{d}");
    assert_eq!(d["usage"], serde_json::json!([]), "{d}");
    assert_eq!(d["filename"], "spare.png");
    assert_eq!(d["byte_size"], tiny_png().len() as u64);
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(d["uploaded_by"], "User ada");
    assert!(d["uploaded_at"].as_i64().is_some());

    let media = ObjectId(id);
    let post = seed_post(&store, "featured-post", Status::Draft).await;
    link(&store, POST_TYPE, post, "featured_media", media).await;

    let page_id = ObjectId(create_page(&state, &cookie, "about", None, "draft").await);
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "block_tree".to_owned(),
        Value::Json(tree_with_nested_image(&uuid)),
    );
    store
        .update(&TypeName::from(PAGE_TYPE), page_id, patch)
        .await
        .unwrap();

    link(&store, USER_TYPE, admin, "avatar_media", media).await;

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/settings",
        &cookie,
        Some(serde_json::json!({ "values": { "site.logo": id } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let (st, w) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        Some("Badge"),
        Some(serde_json::json!({ "media": id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{w}");

    let (st, d) = do_json(
        &state,
        "GET",
        &format!("/admin/api/media/{id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{d}");
    let uses: Vec<(String, String, Option<u64>)> = d["usage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            (
                u["kind"].as_str().unwrap().to_owned(),
                u["entity"].as_str().unwrap().to_owned(),
                u["id"].as_u64(),
            )
        })
        .collect();
    let s = |k: &str, e: &str, i: Option<u64>| (k.to_owned(), e.to_owned(), i);
    assert_eq!(
        uses,
        vec![
            s("featured", "post", Some(post.0)),
            s("inline", "page", Some(page_id.0)),
            s("avatar", "user", Some(admin.0)),
            s("setting", "settings", None),
            s("widget", "widget", w["id"].as_u64()),
        ],
        "{d}"
    );
    let usage = d["usage"].as_array().unwrap();
    assert_eq!(usage[0]["label"], "Title featured-post");
    assert_eq!(usage[0]["status"], "draft");
    assert_eq!(usage[1]["label"], "Page about");
    assert!(
        usage[3]["label"]
            .as_str()
            .unwrap()
            .starts_with("Site settings"),
        "{d}"
    );
    assert!(usage.iter().all(|u| u["hidden"] == false));
}

/// An Author's image used in ANOTHER author's draft: the use is reported (so the
/// delete refusal makes sense) but the draft's id and title are not.
#[tokio::test]
async fn media_detail_hides_another_authors_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let aya = seed_user(&store, "aya", "passwordpassword", "author").await;
    let ben = seed_user(&store, "ben", "passwordpassword", "author").await;
    let mine = seed_media(&store, "aya-img").await;
    link_uploader(&store, mine, aya).await;

    let theirs = seed_post(&store, "secret-draft", Status::Draft).await;
    set_author(&store, theirs, ben).await;
    link(&store, POST_TYPE, theirs, "featured_media", mine).await;
    let own = seed_post(&store, "own-draft", Status::Draft).await;
    set_author(&store, own, aya).await;
    link(&store, POST_TYPE, own, "featured_media", mine).await;

    let cookie = cookie_for(&state, "aya").await;
    let (st, d) = do_json(
        &state,
        "GET",
        &format!("/admin/api/media/{}", mine.0),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{d}");
    let usage = d["usage"].as_array().unwrap();
    assert_eq!(usage.len(), 2, "{d}");
    let hidden = usage
        .iter()
        .find(|u| u["hidden"] == true)
        .expect("one hidden use");
    assert!(hidden["id"].is_null() && hidden["label"] == "", "{d}");
    assert!(!d.to_string().contains("secret-draft"), "{d}");
    let shown = usage
        .iter()
        .find(|u| u["hidden"] == false)
        .expect("one shown use");
    assert_eq!(shown["id"], own.0);
    assert_eq!(shown["label"], "Title own-draft");

    // The 409 on delete names the hidden use without leaking it either.
    let (st, body) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/media/{}", mine.0),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    let msg = body["error"].as_str().unwrap();
    assert!(msg.contains("another author's post"), "{msg}");
    assert!(!msg.contains("secret-draft"), "{msg}");
}

/// PUT sets the alt text (trimmed) and the search text derived from it; the list and
/// detail read it back; a too-long alt is a 400 naming the `alt` field.
#[tokio::test]
async fn media_alt_text_edit_persists() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "aya", "passwordpassword", "author").await;
    let cookie = cookie_for(&state, "aya").await;
    let (id, _) = upload(&state, &cookie, "harbour.png", "").await;
    let uri = format!("/admin/api/media/{id}");

    let (st, d) = do_json(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(serde_json::json!({ "alt": "  Boats in the harbour at dusk " })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{d}");
    assert_eq!(d["alt"], "Boats in the harbour at dusk");

    let obj = store
        .get(&TypeName::from(MEDIA_TYPE), ObjectId(id))
        .await
        .unwrap();
    assert_eq!(
        obj.get("plaintext"),
        Some(&Value::String(
            "Boats in the harbour at dusk harbour.png".to_owned()
        ))
    );
    let (_, list) = do_json(&state, "GET", "/admin/api/media", &cookie, None).await;
    assert_eq!(list["items"][0]["alt"], "Boats in the harbour at dusk");

    let (st, body) = do_json(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(serde_json::json!({ "alt": "x".repeat(2001) })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "alt");
    let (_, d) = do_json(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(
        d["alt"], "Boats in the harbour at dusk",
        "a rejected edit writes nothing"
    );
}

/// Every item route: no session → 401; a Subscriber/Contributor → 403; an Author on
/// another author's (or an unattributed) upload → 403; an Editor reaches anyone's;
/// a missing id → 404.
#[tokio::test]
async fn media_item_routes_enforce_auth_and_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let aya = seed_user(&store, "aya", "passwordpassword", "author").await;
    seed_user(&store, "ben", "passwordpassword", "author").await;
    seed_user(&store, "edi", "passwordpassword", "editor").await;
    seed_user(&store, "con", "passwordpassword", "contributor").await;
    let ayas = seed_media(&store, "aya-img").await;
    link_uploader(&store, ayas, aya).await;
    let orphan = seed_media(&store, "orphan-img").await;

    let alt = || Some(serde_json::json!({ "alt": "x" }));
    let item = |id: ObjectId| format!("/admin/api/media/{}", id.0);

    for (method, body) in [("GET", None), ("PUT", alt()), ("DELETE", None)] {
        let (st, _) = do_json(&state, method, &item(ayas), "", body.clone()).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{method} without a session");
        let con = cookie_for(&state, "con").await;
        let (st, _) = do_json(&state, method, &item(ayas), &con, body.clone()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} as a contributor");
        let ben = cookie_for(&state, "ben").await;
        let (st, _) = do_json(&state, method, &item(ayas), &ben, body.clone()).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{method} on another author's upload"
        );
        let aya_c = cookie_for(&state, "aya").await;
        let (st, _) = do_json(&state, method, &item(orphan), &aya_c, body.clone()).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{method} on an unattributed upload"
        );
        let edi = cookie_for(&state, "edi").await;
        let (st, _) = do_json(
            &state,
            method,
            &item(ObjectId(9_999_999)),
            &edi,
            body.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{method} on a missing id");
    }
    // The list needs a session and UploadMedia too.
    let (st, _) = do_json(&state, "GET", "/admin/api/media", "", None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let con = cookie_for(&state, "con").await;
    let (st, _) = do_json(&state, "GET", "/admin/api/media", &con, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Nothing above changed aya's upload; an Editor may edit and delete it.
    let edi = cookie_for(&state, "edi").await;
    let (st, d) = do_json(&state, "PUT", &item(ayas), &edi, alt()).await;
    assert_eq!(st, StatusCode::OK, "{d}");
    let (st, _) = do_json(&state, "DELETE", &item(ayas), &edi, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

/// Delete is refused (409, nothing removed) while a post features the image or a
/// post body embeds it; once both uses are gone it removes the row AND the bytes,
/// and the public URL stops serving.
#[tokio::test]
async fn media_delete_refuses_while_used_then_removes_row_and_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let aya = seed_user(&store, "aya", "passwordpassword", "author").await;
    let cookie = cookie_for(&state, "aya").await;
    let (id, uuid) = upload(&state, &cookie, "doomed.png", "").await;
    let uri = format!("/admin/api/media/{id}");
    let blob = BlobKey(format!("media/{uuid}.png"));
    assert!(state.blobs.exists(&blob).await.unwrap());

    let post = seed_post(&store, "uses-it", Status::Published).await;
    set_author(&store, post, aya).await;
    link(&store, POST_TYPE, post, "featured_media", ObjectId(id)).await;
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "block_tree".to_owned(),
        Value::Json(tree_with_nested_image(&uuid)),
    );
    store
        .update(&TypeName::from(POST_TYPE), post, patch)
        .await
        .unwrap();

    let (st, body) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    let msg = body["error"].as_str().unwrap();
    assert!(msg.contains("2 places"), "{msg}");
    assert!(
        msg.contains("featured image of post \"Title uses-it\""),
        "{msg}"
    );
    assert!(msg.contains("image in post \"Title uses-it\""), "{msg}");
    assert!(
        store
            .get(&TypeName::from(MEDIA_TYPE), ObjectId(id))
            .await
            .is_ok()
    );
    assert!(
        state.blobs.exists(&blob).await.unwrap(),
        "a refused delete keeps the bytes"
    );

    // Drop the featured use: the inline one still blocks.
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post,
        field: "featured_media".to_owned(),
    };
    store.unlink(&edge, ObjectId(id)).await.unwrap();
    let (st, body) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("1 place:"),
        "{body}"
    );

    // Drop the inline use: now it goes.
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "block_tree".to_owned(),
        Value::Json(one_paragraph("no image")),
    );
    store
        .update(&TypeName::from(POST_TYPE), post, patch)
        .await
        .unwrap();
    let (st, _) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    let (st, _) = do_json(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "the row is gone");
    assert!(
        !state.blobs.exists(&blob).await.unwrap(),
        "the bytes are gone"
    );
    let req = Request::builder()
        .uri(format!("/media/{uuid}"))
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::NOT_FOUND,
        "the public URL stops serving"
    );
    let (_, list) = do_json(&state, "GET", "/admin/api/media", &cookie, None).await;
    assert_eq!(list["total"], 0);
}

/// A setting or widget holding the id blocks delete too (they hold it as plain
/// data no store cascade reaches).
#[tokio::test]
async fn media_delete_is_refused_while_the_site_logo_or_a_widget_uses_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ada", "passwordpassword", "administrator").await;
    let cookie = cookie_for(&state, "ada").await;
    let (logo, _) = upload(&state, &cookie, "logo.png", "").await;
    let (badge, _) = upload(&state, &cookie, "badge.png", "").await;

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/settings",
        &cookie,
        Some(serde_json::json!({ "values": { "site.logo": logo } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, w) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        None,
        Some(serde_json::json!({ "media": badge })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{w}");

    for id in [logo, badge] {
        let (st, body) = do_json(
            &state,
            "DELETE",
            &format!("/admin/api/media/{id}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{id}: {body}");
        assert!(
            store
                .get(&TypeName::from(MEDIA_TYPE), ObjectId(id))
                .await
                .is_ok()
        );
    }
}
