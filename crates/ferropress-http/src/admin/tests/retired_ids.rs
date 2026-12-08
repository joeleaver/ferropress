//! Every hard delete retires the id it frees (`ferropress_core::id_fence`). The store
//! starts its id counter at one past the highest id it holds when it opens, so without the
//! fence the newest object, once deleted, gives its id to the next object created after a
//! restart. Each test here deletes the newest object of one kind through the admin API,
//! restarts, creates another of the same kind, and checks that the old id names nothing:
//! the new object has a higher id, and a stale request for the old id (an agent repeating
//! a delete, an admin tab left open) is a 404 rather than an action on the new object.

use super::*;

use ferropress_core::status::Status;
use ferropress_core::{COMMENT_TYPE, CommentStatus};
use tempfile::TempDir;

use super::media_library::upload;

/// An admin app over an on-disk store, signed in as the administrator `jane`.
struct Site {
    dir: TempDir,
    store: Arc<dyn RhypeStore>,
    state: AppState,
    cookie: String,
}

impl Site {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (store, state) = boot_on_disk(dir.path());
        let cookie = admin_cookie(&state, &store).await;
        Site {
            dir,
            store,
            state,
            cookie,
        }
    }

    /// Close the store and open it again, as a server restart does, and sign in again.
    async fn restart(self) -> Self {
        let Site {
            dir, store, state, ..
        } = self;
        drop(state);
        drop(store);
        let (store, state) = boot_on_disk(dir.path());
        let cookie = login_cookie(&state, "jane").await;
        Site {
            dir,
            store,
            state,
            cookie,
        }
    }

    async fn call(
        &self,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        req(&self.state, method, uri, &self.cookie, body).await
    }

    /// Send a request that must succeed; answer its body.
    async fn ok(
        &self,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> serde_json::Value {
        let (status, json) = self.call(method, uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {json}");
        json
    }

    /// The deleted object `old` is retired: `new`, created after a restart, did not get its
    /// id, and a stale `DELETE {base}/{old}` finds nothing rather than deleting `new`.
    async fn assert_retired(&self, base: &str, old: u64, new: u64) {
        assert!(
            new > old,
            "the id of the deleted object ({old}) was handed out again: got {new}"
        );
        let (status, body) = self.call("DELETE", &format!("{base}/{old}"), None).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "a stale delete of {old}: {body}"
        );
    }
}

fn id(json: &serde_json::Value, pointer: &str) -> u64 {
    json.pointer(pointer)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_else(|| panic!("no id at {pointer} in {json}"))
}

#[tokio::test]
async fn a_deleted_media_items_id_is_not_reused() {
    let site = Site::new().await;
    let (old, _) = upload(&site.state, &site.cookie, "old.png", "old").await;
    site.ok("DELETE", &format!("/admin/api/media/{old}"), None)
        .await;

    let site = site.restart().await;
    let (new, _) = upload(&site.state, &site.cookie, "new.png", "new").await;
    site.assert_retired("/admin/api/media", old, new).await;
    let (status, _) = site
        .call("GET", &format!("/admin/api/media/{old}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// Categories and tags share one delete path; both kinds are checked.
#[tokio::test]
async fn a_deleted_terms_id_is_not_reused() {
    for taxonomy in ["category", "tag"] {
        let site = Site::new().await;
        seed_taxonomy(&site.store, taxonomy, taxonomy == "category", true).await;
        let term = |name: &str| Some(serde_json::json!({ "taxonomy": taxonomy, "name": name }));
        let old = id(
            &site.ok("POST", "/admin/api/terms", term("Old")).await,
            "/id",
        );
        site.ok("DELETE", &format!("/admin/api/terms/{old}"), None)
            .await;

        let site = site.restart().await;
        let new = id(
            &site.ok("POST", "/admin/api/terms", term("New")).await,
            "/id",
        );
        site.assert_retired("/admin/api/terms", old, new).await;
    }
}

#[tokio::test]
async fn a_deleted_menus_id_is_not_reused() {
    let site = Site::new().await;
    let menu = |name: &str| Some(serde_json::json!({ "name": name }));
    let old = id(
        &site.ok("POST", "/admin/api/menus", menu("Old")).await,
        "/id",
    );
    site.ok("DELETE", &format!("/admin/api/menus/{old}"), None)
        .await;

    let site = site.restart().await;
    let new = id(
        &site.ok("POST", "/admin/api/menus", menu("New")).await,
        "/id",
    );
    site.assert_retired("/admin/api/menus", old, new).await;
    let (status, _) = site
        .call("GET", &format!("/admin/api/menus/{old}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A menu item dropped by a whole-tree save is retired too, so an item id an editor or an
/// agent still holds can't come to name an item added later.
#[tokio::test]
async fn a_dropped_menu_items_id_is_not_reused() {
    let site = Site::new().await;
    let menu = id(
        &site
            .ok(
                "POST",
                "/admin/api/menus",
                Some(serde_json::json!({ "name": "Main" })),
            )
            .await,
        "/id",
    );
    let items_uri = format!("/admin/api/menus/{menu}/items");
    let item = |label: &str| {
        serde_json::json!({ "client_id": "a", "label": label,
                            "target": { "kind": "custom", "url": "/blog" } })
    };
    let detail = site
        .ok(
            "PUT",
            &items_uri,
            Some(serde_json::json!({ "rev": 0, "items": [item("Old")] })),
        )
        .await;
    let old = id(&detail, "/items/0/id");
    let rev = detail["rev"].clone();
    site.ok(
        "PUT",
        &items_uri,
        Some(serde_json::json!({ "rev": rev, "items": [] })),
    )
    .await;

    let site = site.restart().await;
    let detail = site
        .ok("GET", &format!("/admin/api/menus/{menu}"), None)
        .await;
    let rev = detail["rev"].clone();
    let detail = site
        .ok(
            "PUT",
            &items_uri,
            Some(serde_json::json!({ "rev": rev, "items": [item("New")] })),
        )
        .await;
    let new = id(&detail, "/items/0/id");
    assert!(
        new > old,
        "the dropped item's id ({old}) was handed out again: got {new}"
    );
}

/// The case that matters most: a session cookie names its user by id. Were a deleted
/// user's id handed out again, their cookie would sign in as the new user.
#[tokio::test]
async fn a_deleted_users_id_is_not_reused_and_their_session_stays_dead() {
    let site = Site::new().await;
    let user = |name: &str| {
        Some(serde_json::json!({
            "username": name, "email": format!("{name}@example.test"),
            "role": "author", "password": "hunter2hunter2"
        }))
    };
    let old = id(
        &site.ok("POST", "/admin/api/users", user("bob")).await,
        "/user/id",
    );
    let bobs_cookie = login_cookie(&site.state, "bob").await;
    site.ok("DELETE", &format!("/admin/api/users/{old}"), None)
        .await;

    let site = site.restart().await;
    let new = id(
        &site.ok("POST", "/admin/api/users", user("carol")).await,
        "/user/id",
    );
    site.assert_retired("/admin/api/users", old, new).await;
    let (status, me) = do_json(&site.state, "GET", "/admin/api/me", &bobs_cookie, None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the deleted user's cookie must not sign anyone in: {me}"
    );
}

/// Seed a comment on `post`, already in the trash so it can be deleted for good.
async fn seed_trashed_comment(store: &Arc<dyn RhypeStore>, post: ObjectId) -> u64 {
    let mut f: FieldMap = HashMap::new();
    f.insert(
        "status".to_owned(),
        Value::String(CommentStatus::Trash.as_str().to_owned()),
    );
    f.insert("author_name".to_owned(), Value::String("ann".to_owned()));
    f.insert("body".to_owned(), Value::String("hello".to_owned()));
    f.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    f.insert("post".to_owned(), Value::U64(post.0));
    store
        .create(&TypeName::from(COMMENT_TYPE), f)
        .await
        .expect("seed comment")
        .0
}

#[tokio::test]
async fn a_deleted_comments_id_is_not_reused() {
    let site = Site::new().await;
    let post = seed_post(&site.store, "hello", Status::Published).await;
    let old = seed_trashed_comment(&site.store, post).await;
    site.ok("DELETE", &format!("/admin/api/comments/{old}"), None)
        .await;

    let site = site.restart().await;
    let new = seed_trashed_comment(&site.store, post).await;
    site.assert_retired("/admin/api/comments", old, new).await;
}

#[tokio::test]
async fn a_deleted_widgets_id_is_not_reused() {
    let site = Site::new().await;
    let widget = |content: &str| Some(serde_json::json!({ "content": content }));
    let (status, created) = create_widget(
        &site.state,
        &site.cookie,
        "sidebar",
        "text",
        None,
        widget("old"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let old = id(&created, "/id");
    site.ok("DELETE", &format!("/admin/api/widgets/{old}"), None)
        .await;

    let site = site.restart().await;
    let (status, created) = create_widget(
        &site.state,
        &site.cookie,
        "sidebar",
        "text",
        None,
        widget("new"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    site.assert_retired("/admin/api/widgets", old, id(&created, "/id"))
        .await;
}

#[tokio::test]
async fn a_deleted_redirects_id_is_not_reused() {
    let site = Site::new().await;
    let redirect = |from: &str| Some(serde_json::json!({ "from_path": from, "to_path": "/to" }));
    let old = id(
        &site
            .ok("POST", "/admin/api/redirects", redirect("/old"))
            .await,
        "/redirect/id",
    );
    site.ok("DELETE", &format!("/admin/api/redirects/{old}"), None)
        .await;

    let site = site.restart().await;
    let new = id(
        &site
            .ok("POST", "/admin/api/redirects", redirect("/new"))
            .await,
        "/redirect/id",
    );
    site.assert_retired("/admin/api/redirects", old, new).await;
}

/// A revoke sent later from a token list read before (another tab, an agent) must never
/// revoke a token minted since.
#[tokio::test]
async fn a_revoked_api_tokens_id_is_not_reused() {
    const TOKENS: &str = "/admin/api/profile/tokens";
    let site = Site::new().await;
    let token = |name: &str| Some(serde_json::json!({ "name": name }));
    let old = id(&site.ok("POST", TOKENS, token("old")).await, "/token/id");
    site.ok("DELETE", &format!("{TOKENS}/{old}"), None).await;

    let site = site.restart().await;
    let new = id(&site.ok("POST", TOKENS, token("new")).await, "/token/id");
    site.assert_retired(TOKENS, old, new).await;
}
