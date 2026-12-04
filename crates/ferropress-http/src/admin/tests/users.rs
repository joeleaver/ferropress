//! The Users API contract: Administrator-only, create, role change (effective on
//! the target's next request), password reset (signs the target out), delete
//! (reassign or refuse), and the guards that keep the site administrable.

use super::*;

const PW: &str = "hunter2hunter2";

/// Seed `slug` with `role` and return (id, session cookie).
async fn user_with_session(
    state: &AppState,
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    role: &str,
) -> (ObjectId, String) {
    let id = seed_user(store, slug, PW, role).await;
    let (status, cookie, _) = do_login(state, slug, PW).await;
    assert_eq!(status, StatusCode::OK, "login {slug}");
    (id, session_pair(&cookie.unwrap()))
}

fn author_of_post(post: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post,
        field: "author".to_owned(),
    }
}

#[tokio::test]
async fn every_users_endpoint_is_administrator_only() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let (_, editor) = user_with_session(&state, &store, "ed", "editor").await;
    let (target, _) = user_with_session(&state, &store, "sam", "subscriber").await;
    let t = target.0;
    let calls: [(&str, String, Option<serde_json::Value>); 5] = [
        ("GET", "/admin/api/users".to_owned(), None),
        (
            "POST",
            "/admin/api/users".to_owned(),
            Some(serde_json::json!({
                "username": "x", "email": "x@x.test", "role": "author", "password": PW
            })),
        ),
        (
            "PUT",
            format!("/admin/api/users/{t}"),
            Some(serde_json::json!({ "role": "administrator" })),
        ),
        (
            "PUT",
            format!("/admin/api/users/{t}/password"),
            Some(serde_json::json!({ "password": "new-password-1" })),
        ),
        ("DELETE", format!("/admin/api/users/{t}"), None),
    ];
    for (method, uri, body) in calls {
        let (status, _) = do_json(&state, method, &uri, "", body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {uri} signed out"
        );
        let (status, _) = do_json(&state, method, &uri, &editor, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} as Editor");
    }
    // Nothing changed.
    let row = store.get(&TypeName::from(USER_TYPE), target).await.unwrap();
    assert_eq!(
        row.get("role"),
        Some(&Value::String("subscriber".to_owned()))
    );
}

#[tokio::test]
async fn create_lists_and_signs_in_a_new_user() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;

    let (status, body) = do_json(
        &state,
        "POST",
        "/admin/api/users",
        &admin,
        Some(serde_json::json!({
            "username": " ann ", "email": "ann@example.test", "role": "Author",
            "password": "ann-password"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["user"]["username"], "ann");
    assert_eq!(body["user"]["display_name"], "ann");
    assert_eq!(body["user"]["role"], "author");
    assert!(body["user"].get("password_hash").is_none());
    assert_eq!(body["user"]["password_set"], true);

    let (status, _, me) = do_login(&state, "ann", "ann-password").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["user"]["role"], "author");

    // The list shows both accounts, by username, with their roles and content counts.
    let ann = ObjectId(body["user"]["id"].as_u64().unwrap());
    let post = seed_post(&store, "anns-post", Status::Draft).await;
    set_author(&store, post, ann).await;
    let (status, list) = do_json(&state, "GET", "/admin/api/users", &admin, None).await;
    assert_eq!(status, StatusCode::OK);
    let users = list["users"].as_array().unwrap();
    let names: Vec<_> = users
        .iter()
        .map(|u| u["username"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["ann", "jane"]);
    assert_eq!(users[0]["posts"], 1);
    assert_eq!(users[0]["pages"], 0);
    assert_eq!(users[1]["role"], "administrator");
}

#[tokio::test]
async fn create_names_the_field_it_rejects() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;
    let base = serde_json::json!({
        "username": "bob", "email": "bob@example.test", "role": "editor", "password": PW
    });
    let cases = [
        ("username", serde_json::json!("jane"), StatusCode::CONFLICT),
        (
            "username",
            serde_json::json!("bob smith"),
            StatusCode::BAD_REQUEST,
        ),
        (
            "email",
            serde_json::json!("jane@example.test"),
            StatusCode::CONFLICT,
        ),
        (
            "email",
            serde_json::json!("not-an-email"),
            StatusCode::BAD_REQUEST,
        ),
        ("role", serde_json::json!("root"), StatusCode::BAD_REQUEST),
        (
            "password",
            serde_json::json!("short"),
            StatusCode::BAD_REQUEST,
        ),
    ];
    for (field, value, want) in cases {
        let mut body = base.clone();
        body[field] = value.clone();
        let (status, err) = do_json(&state, "POST", "/admin/api/users", &admin, Some(body)).await;
        assert_eq!(status, want, "{field}={value}: {err}");
        assert_eq!(err["field"], field, "{field}={value}");
    }
    let (_, list) = do_json(&state, "GET", "/admin/api/users", &admin, None).await;
    assert_eq!(
        list["users"].as_array().unwrap().len(),
        1,
        "nothing was created"
    );
}

#[tokio::test]
async fn a_role_change_applies_to_the_targets_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;
    let (author, author_cookie) = user_with_session(&state, &store, "ann", "author").await;
    assert_eq!(
        status_of(&state, "/admin/api/posts", &author_cookie).await,
        StatusCode::OK
    );

    let uri = format!("/admin/api/users/{}", author.0);
    let (status, body) = do_json(
        &state,
        "PUT",
        &uri,
        &admin,
        Some(serde_json::json!({ "role": "subscriber", "display_name": "Ann A." })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["user"]["role"], "subscriber");
    assert_eq!(body["user"]["display_name"], "Ann A.");

    // Same cookie, next request: now a Subscriber.
    assert_eq!(
        status_of(&state, "/admin/api/posts", &author_cookie).await,
        StatusCode::FORBIDDEN
    );
    let (_, me) = do_json(&state, "GET", "/admin/api/me", &author_cookie, None).await;
    assert_eq!(me["user"]["role"], "subscriber");
}

#[tokio::test]
async fn an_administrator_cannot_change_their_own_role_or_delete_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let (me, admin) = user_with_session(&state, &store, "root", "administrator").await;
    let uri = format!("/admin/api/users/{}", me.0);

    let (status, err) = do_json(
        &state,
        "PUT",
        &uri,
        &admin,
        Some(serde_json::json!({ "role": "editor" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["field"], "role");
    // Re-sending their current role is not a change, so it is fine.
    let (status, _) = do_json(
        &state,
        "PUT",
        &uri,
        &admin,
        Some(serde_json::json!({ "role": "administrator" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = do_json(&state, "DELETE", &uri, &admin, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = do_json(
        &state,
        "PUT",
        &format!("{uri}/password"),
        &admin,
        Some(serde_json::json!({ "password": "another-password" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "own password goes via the profile"
    );
    assert_eq!(
        status_of(&state, "/admin/api/users", &admin).await,
        StatusCode::OK
    );
}

/// Two Administrators demoting each other at the same moment: one wins, the other
/// is refused, and the site keeps an Administrator.
///
/// The user lock is held while both requests start, so both pass the extractor
/// as Administrators and queue on the lock; only the re-check made inside the
/// lock can then refuse the second. (Without holding it, the requests could run
/// one after the other and the extractor alone would refuse the second.)
#[tokio::test]
async fn mutual_demotion_leaves_an_administrator() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let (a, a_cookie) = user_with_session(&state, &store, "a", "administrator").await;
    let (b, b_cookie) = user_with_session(&state, &store, "b", "administrator").await;
    let demote = serde_json::json!({ "role": "editor" });
    let request = |target: ObjectId, cookie: String| {
        let (state, demote) = (state.clone(), demote.clone());
        tokio::spawn(async move {
            let uri = format!("/admin/api/users/{}", target.0);
            do_json(&state, "PUT", &uri, &cookie, Some(demote)).await.0
        })
    };
    let held = state.user_lock.clone().lock_owned().await;
    let (first, second) = (request(b, a_cookie), request(a, b_cookie));
    // Let both run up to the lock. They can get no further while it is held.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!first.is_finished() && !second.is_finished());
    drop(held);
    let mut statuses = [first.await.unwrap(), second.await.unwrap()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN]);
    let admins = ferropress_core::users::count_with_role(
        store.as_ref(),
        ferropress_core::Role::Administrator,
    )
    .await
    .unwrap();
    assert_eq!(admins, 1);
}

#[tokio::test]
async fn a_password_reset_signs_the_target_out() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;
    let (ann, ann_cookie) = user_with_session(&state, &store, "ann", "author").await;
    let uri = format!("/admin/api/users/{}/password", ann.0);

    let (status, err) = do_json(
        &state,
        "PUT",
        &uri,
        &admin,
        Some(serde_json::json!({ "password": "short" })),
    )
    .await;
    assert_eq!(
        (status, err["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("password"))
    );
    assert_eq!(
        status_of(&state, "/admin/api/me", &ann_cookie).await,
        StatusCode::OK
    );

    let (status, _) = do_json(
        &state,
        "PUT",
        &uri,
        &admin,
        Some(serde_json::json!({ "password": "brand-new-password" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        status_of(&state, "/admin/api/me", &ann_cookie).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        do_login(&state, "ann", PW).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        do_login(&state, "ann", "brand-new-password").await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn deleting_an_author_refuses_without_an_heir_and_reassigns_with_one() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;
    let (ann, ann_cookie) = user_with_session(&state, &store, "ann", "author").await;
    let (heir, _) = user_with_session(&state, &store, "ed", "editor").await;
    let post = seed_post(&store, "anns-post", Status::Published).await;
    set_author(&store, post, ann).await;
    let uri = format!("/admin/api/users/{}", ann.0);

    let (status, err) = do_json(&state, "DELETE", &uri, &admin, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["field"], "reassign_to");
    assert!(err["error"].as_str().unwrap().contains("1 post"), "{err}");
    let (status, err) = do_json(
        &state,
        "DELETE",
        &format!("{uri}?reassign_to=999999"),
        &admin,
        None,
    )
    .await;
    assert_eq!(
        (status, err["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("reassign_to"))
    );
    assert_eq!(
        status_of(&state, "/admin/api/me", &ann_cookie).await,
        StatusCode::OK
    );

    let (status, _) = do_json(
        &state,
        "DELETE",
        &format!("{uri}?reassign_to={}", heir.0),
        &admin,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let authors: Vec<ObjectId> = store
        .get_links(&author_of_post(post))
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(authors, [heir], "the post now belongs to the heir alone");
    assert_eq!(
        status_of(&state, "/admin/api/me", &ann_cookie).await,
        StatusCode::UNAUTHORIZED,
        "the deleted user's session ends"
    );
    assert_eq!(
        status_of(&state, &format!("/admin/api/posts/{}", post.0), &admin).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_user_without_content_is_deleted_outright() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = admin_cookie(&state, &store).await;
    let (sam, _) = user_with_session(&state, &store, "sam", "subscriber").await;
    let uri = format!("/admin/api/users/{}", sam.0);
    let (status, _) = do_json(&state, "DELETE", &uri, &admin, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = do_json(&state, "DELETE", &uri, &admin, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The status of an authenticated GET.
async fn status_of(state: &AppState, uri: &str, cookie: &str) -> StatusCode {
    do_json(state, "GET", uri, cookie, None).await.0
}
