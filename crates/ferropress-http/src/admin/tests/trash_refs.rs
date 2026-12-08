//! Deleting a post or page for good: what it takes with it (comments, revisions), who may
//! do it, and the guard that keeps anything from linking to its id once it is gone, since
//! the store hands a deleted id to the next object created after a restart.

use super::*;

use ferropress_core::{COMMENT_TYPE, MENU_ITEM_TYPE, REVISION_TYPE};

/// An app over an on-disk store in `dir/db`, so a test can close it and open it again.
fn boot_on_disk(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open(dir.join("db")).expect("open the on-disk store"));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    let admin = AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret(SECRET)),
        bundle_dir: None,
        cookie_secure: false,
        session_ttl_ms: TTL_MS,
    };
    let state = AppState::new(Arc::clone(&store), blobs, theme).with_admin(admin);
    (store, state)
}

async fn put_settings(state: &AppState, cookie: &str, values: serde_json::Value) {
    let (code, body) = req(
        state,
        "PUT",
        "/admin/api/settings",
        cookie,
        Some(serde_json::json!({ "values": values })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "settings: {body}");
}

/// Replace a menu's items (read at its current rev).
async fn put_items(state: &AppState, cookie: &str, menu: u64, items: serde_json::Value) {
    let uri = format!("/admin/api/menus/{menu}");
    let (_, detail) = req(state, "GET", &uri, cookie, None).await;
    let rev = detail["rev"].as_i64().expect("rev");
    let (code, body) = req(
        state,
        "PUT",
        &format!("{uri}/items"),
        cookie,
        Some(serde_json::json!({ "rev": rev, "items": items })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "menu items: {body}");
}

/// Every stored menu item's target, as its JSON.
async fn menu_targets(store: &Arc<dyn RhypeStore>) -> Vec<serde_json::Value> {
    store
        .scan(&TypeName::from(MENU_ITEM_TYPE))
        .await
        .expect("scan items")
        .iter()
        .filter_map(|o| match o.get("target") {
            Some(Value::String(s)) => serde_json::from_str(s).ok(),
            _ => None,
        })
        .collect()
}

/// Scenario: "About" is the static homepage and has a menu item. Deleting it for good is
/// refused while either still points at it (the homepage choice even while the site shows
/// its latest posts, since switching back would restore it). Once both are gone it
/// deletes, and after a restart the next page created takes About's id: neither the
/// homepage nor any menu resolves to it.
#[tokio::test]
async fn a_linked_page_is_kept_until_unlinked_and_its_reused_id_inherits_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_on_disk(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    // Ids come from one counter shared by every type, so everything that outlives About
    // is made first: About is then the newest object when it is deleted.
    let (code, menu) = req(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Main" })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{menu}");
    let menu = menu["id"].as_u64().unwrap();
    put_settings(
        &state,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "posts", "reading.page_on_front": null }),
    )
    .await;
    let about = create_page(&state, &cookie, "about", None, "published").await;
    put_items(
        &state,
        &cookie,
        menu,
        serde_json::json!([{ "client_id": "a", "label": "About us",
                             "target": { "kind": "page", "id": about } }]),
    )
    .await;
    put_settings(
        &state,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "page", "reading.page_on_front": about }),
    )
    .await;

    let base = format!("/admin/api/pages/{about}");
    let (code, _) = req(&state, "POST", &format!("{base}/trash"), &cookie, None).await;
    assert_eq!(code, StatusCode::OK);

    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    let msg = resp["error"].as_str().unwrap();
    assert!(msg.contains("2 places"), "{msg}");
    assert!(
        msg.contains("menu \"Main\" \u{203a} item \"About us\""),
        "{msg}"
    );
    assert!(msg.contains("Homepage"), "{msg}");

    // The menu item goes and the homepage shows the latest posts, but the stored homepage
    // choice still names About: still refused.
    put_items(&state, &cookie, menu, serde_json::json!([])).await;
    put_settings(
        &state,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "posts" }),
    )
    .await;
    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    let msg = resp["error"].as_str().unwrap();
    assert!(msg.contains("1 place: Site settings"), "{msg}");

    put_settings(
        &state,
        &cookie,
        serde_json::json!({ "reading.page_on_front": null }),
    )
    .await;
    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");

    // Restart: close the store and open it again.
    drop(state);
    drop(store);
    let (store, state) = boot_on_disk(tmp.path());
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.expect("login"));
    put_settings(
        &state,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "page" }),
    )
    .await;
    let pricing = create_page(&state, &cookie, "pricing", None, "published").await;
    // The store gives the deleted id to the next object: exactly what makes a link left
    // behind dangerous. (Once ids are never reused, this line goes; the rest still holds.)
    assert_eq!(pricing, about, "the store reuses the deleted id");

    let settings = ferropress_serve::load_site_settings(&store)
        .await
        .expect("settings");
    assert_eq!(
        settings.front_page_id, None,
        "Pricing must not be the homepage"
    );
    assert!(
        !menu_targets(&store)
            .await
            .contains(&serde_json::json!({ "kind": "page", "id": pricing })),
        "no menu item links to Pricing"
    );
}

/// A post linked from a menu is refused the same way.
#[tokio::test]
async fn a_post_in_a_menu_is_not_deleted_for_good() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, post) = do_create(
        &state,
        &cookie,
        post_save_body("news", serde_json::json!({ "status": "draft" })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{post}");
    let post = post["id"].as_u64().unwrap();
    let (_, menu) = req(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Footer" })),
    )
    .await;
    let menu = menu["id"].as_u64().unwrap();
    put_items(
        &state,
        &cookie,
        menu,
        serde_json::json!([{ "client_id": "n", "label": "",
                             "target": { "kind": "post", "id": post } }]),
    )
    .await;
    let base = format!("/admin/api/posts/{post}");
    req(&state, "POST", &format!("{base}/trash"), &cookie, None).await;
    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    assert!(
        resp["error"]
            .as_str()
            .unwrap()
            .contains("menu \"Footer\" \u{203a} an item"),
        "{resp}"
    );
}

/// A Contributor can't delete for good their post an Editor published and then trashed:
/// it carries a publish date, so it needs publish rights. The Editor can.
#[tokio::test]
async fn deleting_a_once_published_post_for_good_needs_publish_rights() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "contributor").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let jane_c = login_cookie(&state, "jane").await;
    let ed_c = login_cookie(&state, "ed").await;

    let (code, post) = do_create(
        &state,
        &jane_c,
        post_save_body("pitch", serde_json::json!({ "status": "draft" })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{post}");
    let id = post["id"].as_u64().unwrap();
    let base = format!("/admin/api/posts/{id}");
    let (code, resp) = req(
        &state,
        "PUT",
        &base,
        &ed_c,
        Some(post_save_body(
            "pitch",
            serde_json::json!({ "status": "published" }),
        )),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "editor publishes: {resp}");
    let (code, _) = req(&state, "POST", &format!("{base}/trash"), &ed_c, None).await;
    assert_eq!(code, StatusCode::OK);

    let (code, resp) = req(&state, "DELETE", &base, &jane_c, None).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{resp}");
    assert!(
        store
            .get(&TypeName::from(POST_TYPE), ObjectId(id))
            .await
            .is_ok(),
        "still there"
    );
    let (code, resp) = req(&state, "DELETE", &base, &ed_c, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    let _ = jane;
}

async fn seed_child(store: &Arc<dyn RhypeStore>, type_name: &str, field: &str, post: u64) {
    let mut f: FieldMap = HashMap::new();
    f.insert(field.to_owned(), Value::U64(post));
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    if type_name == COMMENT_TYPE {
        f.insert("status".to_owned(), Value::String("approved".to_owned()));
        f.insert("body".to_owned(), Value::String("Nice.".to_owned()));
    } else {
        f.insert("kind".to_owned(), Value::String("revision".to_owned()));
        f.insert("title".to_owned(), Value::String("Older".to_owned()));
    }
    store
        .create(&TypeName::from(type_name), f)
        .await
        .expect("seed");
}

async fn count(store: &Arc<dyn RhypeStore>, type_name: &str) -> usize {
    store
        .scan(&TypeName::from(type_name))
        .await
        .expect("scan")
        .len()
}

/// A permanent delete takes the entry's comments and revisions with it, and leaves
/// another post's alone.
#[tokio::test]
async fn deleting_for_good_takes_the_comments_and_revisions_along() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let gone = seed_post(&store, "gone", Status::Published).await.0;
    let kept = seed_post(&store, "kept", Status::Published).await.0;
    for post in [gone, kept] {
        seed_child(&store, COMMENT_TYPE, "post", post).await;
        seed_child(&store, REVISION_TYPE, "parent_post", post).await;
    }
    seed_child(&store, COMMENT_TYPE, "post", gone).await;
    assert_eq!(count(&store, COMMENT_TYPE).await, 3);
    assert_eq!(count(&store, REVISION_TYPE).await, 2);

    let base = format!("/admin/api/posts/{gone}");
    req(&state, "POST", &format!("{base}/trash"), &cookie, None).await;
    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(
        count(&store, COMMENT_TYPE).await,
        1,
        "only kept's comment is left"
    );
    assert_eq!(
        count(&store, REVISION_TYPE).await,
        1,
        "only kept's revision is left"
    );
}
