//! A redirect's origin decides what content writes may do at its source. An
//! administrator's (manual) redirect is never deleted by a post or page taking its path:
//! creating or moving content there is refused, whoever asks and whatever the status, and
//! the redirect survives. An automatic one (recorded when content moved, or stored before
//! the origin was) is retired by content that takes its path, as it always was.

use super::*;

const PW: &str = "hunter2hunter2";
const API: &str = "/admin/api/redirects";

/// An administrator's redirect `from → to`, made through the API.
async fn manual(state: &AppState, admin: &str, from: &str, to: &str) {
    let (code, json) = do_json(
        state,
        "POST",
        API,
        admin,
        Some(serde_json::json!({ "from_path": from, "to_path": to })),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{json}");
    assert_eq!(json["redirect"]["origin"], "manual", "{json}");
}

/// The listed redirects as `(from, to, origin)`.
async fn listed(state: &AppState, admin: &str) -> Vec<(String, String, String)> {
    let (code, json) = do_json(state, "GET", API, admin, None).await;
    assert_eq!(code, StatusCode::OK, "{json}");
    json["redirects"]
        .as_array()
        .expect("redirects")
        .iter()
        .map(|r| {
            let s = |k: &str| r[k].as_str().expect(k).to_owned();
            (s("from_path"), s("to_path"), s("origin"))
        })
        .collect()
}

fn row(from: &str, to: &str, origin: &str) -> (String, String, String) {
    (from.to_owned(), to.to_owned(), origin.to_owned())
}

/// A content write refused because of the manual redirect from `from`: a 409 on `field`
/// whose message names the redirect and says an administrator must delete it.
#[track_caller]
fn assert_refused_by_redirect(got: (StatusCode, serde_json::Value), field: &str, from: &str) {
    let (code, json) = got;
    assert_eq!(code, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["field"], field, "{json}");
    let message = json["error"].as_str().expect("error message");
    assert!(message.contains(&format!("{from:?}")), "{message}");
    assert!(
        message.contains("an administrator must delete it"),
        "{message}"
    );
}

fn post_body(slug: &str, status: &str) -> serde_json::Value {
    serde_json::json!({
        "title": format!("Post {slug}"),
        "slug": slug,
        "status": status,
        "block_tree": one_paragraph("body"),
    })
}

fn page_body(slug: &str, status: &str, parent: Option<u64>) -> serde_json::Value {
    serde_json::json!({
        "title": format!("Page {slug}"),
        "slug": slug,
        "status": status,
        "block_tree": one_paragraph("body"),
        "parent": parent,
    })
}

/// An Administrator, an Editor's session, and the state.
async fn admin_and_editor(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, String, String) {
    let (store, state) = boot(dir);
    let admin = admin_cookie(&state, &store).await;
    seed_user(&store, "ed", PW, "editor").await;
    let editor = login_cookie(&state, "ed").await;
    (store, state, admin, editor)
}

#[tokio::test]
async fn an_editor_cannot_create_content_on_a_manual_redirects_path() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state, admin, editor) = admin_and_editor(dir.path()).await;
    manual(&state, &admin, "/sms-old", "/sms-opt-in").await;
    manual(&state, &admin, "/wp/sms-opt-in", "/sms-opt-in").await;

    for status in ["draft", "published"] {
        assert_refused_by_redirect(
            do_json(
                &state,
                "POST",
                "/admin/api/posts",
                &editor,
                Some(post_body("sms-old", status)),
            )
            .await,
            "slug",
            "/sms-old",
        );
        assert_refused_by_redirect(
            req(
                &state,
                "POST",
                "/admin/api/pages",
                &editor,
                Some(page_body("sms-old", status, None)),
            )
            .await,
            "slug",
            "/sms-old",
        );
    }
    // A nested page, the reported case: a draft child at `wp/sms-opt-in`.
    let wp = create_page(&state, &editor, "wp", None, "draft").await;
    assert_refused_by_redirect(
        req(
            &state,
            "POST",
            "/admin/api/pages",
            &editor,
            Some(page_body("sms-opt-in", "draft", Some(wp))),
        )
        .await,
        "slug",
        "/wp/sms-opt-in",
    );

    assert_eq!(
        listed(&state, &admin).await,
        vec![
            row("/sms-old", "/sms-opt-in", "manual"),
            row("/wp/sms-opt-in", "/sms-opt-in", "manual"),
        ],
        "both redirects survive"
    );
}

#[tokio::test]
async fn an_editor_cannot_move_content_onto_a_manual_redirects_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin, editor) = admin_and_editor(dir.path()).await;
    manual(&state, &admin, "/sms-old", "/sms-opt-in").await;
    manual(&state, &admin, "/wp/kid", "/elsewhere").await;
    manual(&state, &admin, "/moved/kid", "/elsewhere").await;

    // A post renamed onto it.
    let (code, json) = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &editor,
        Some(post_body("mine", "draft")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    let post = json["id"].as_u64().unwrap();
    assert_refused_by_redirect(
        do_json(
            &state,
            "PUT",
            &format!("/admin/api/posts/{post}"),
            &editor,
            Some(post_body("sms-old", "draft")),
        )
        .await,
        "slug",
        "/sms-old",
    );

    // A page renamed onto it, re-parented onto one, and a parent renamed so a CHILD's path
    // lands on one.
    let page = create_page(&state, &editor, "pg", None, "draft").await;
    assert_refused_by_redirect(
        req(
            &state,
            "PUT",
            &format!("/admin/api/pages/{page}"),
            &editor,
            Some(page_body("sms-old", "draft", None)),
        )
        .await,
        "slug",
        "/sms-old",
    );
    let wp = create_page(&state, &editor, "wp", None, "published").await;
    let kid = create_page(&state, &editor, "kid", None, "draft").await;
    assert_refused_by_redirect(
        req(
            &state,
            "PUT",
            &format!("/admin/api/pages/{kid}"),
            &editor,
            Some(page_body("kid", "draft", Some(wp))),
        )
        .await,
        "parent",
        "/wp/kid",
    );
    let boxed = create_page(&state, &editor, "box", None, "published").await;
    create_page(&state, &editor, "kid", Some(boxed), "published").await;
    assert_refused_by_redirect(
        req(
            &state,
            "PUT",
            &format!("/admin/api/pages/{boxed}"),
            &editor,
            Some(page_body("moved", "published", None)),
        )
        .await,
        "slug",
        "/moved/kid",
    );

    // Nothing moved, and every redirect survives.
    assert_eq!(page_path(&store, page).await, "pg");
    assert_eq!(page_path(&store, kid).await, "kid");
    assert_eq!(page_path(&store, boxed).await, "box");
    let (_, json) = do_json(
        &state,
        "GET",
        &format!("/admin/api/posts/{post}"),
        &editor,
        None,
    )
    .await;
    assert_eq!(json["slug"], "mine");
    assert_eq!(
        listed(&state, &admin).await,
        vec![
            row("/moved/kid", "/elsewhere", "manual"),
            row("/sms-old", "/sms-opt-in", "manual"),
            row("/wp/kid", "/elsewhere", "manual"),
        ]
    );
}

#[tokio::test]
async fn content_still_retires_an_automatic_redirect_at_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin, editor) = admin_and_editor(dir.path()).await;
    // Two moves record two automatic rows: /about → /company and /post-a → /post-b.
    let about = create_page(&state, &editor, "about", None, "published").await;
    let (code, json) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{about}"),
        &editor,
        Some(page_body("company", "published", None)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    let (_, json) = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &editor,
        Some(post_body("post-a", "published")),
    )
    .await;
    let post = json["id"].as_u64().unwrap();
    let (code, json) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{post}"),
        &editor,
        Some(post_body("post-b", "published")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(
        listed(&state, &admin).await,
        vec![
            row("/about", "/company", "auto"),
            row("/post-a", "/post-b", "auto"),
        ]
    );

    // A draft created at one, and a page renamed onto the other, each retire it.
    let (code, json) = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &editor,
        Some(post_body("about", "draft")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    let other = create_page(&state, &editor, "other", None, "draft").await;
    let (code, json) = req(
        &state,
        "PUT",
        &format!("/admin/api/pages/{other}"),
        &editor,
        Some(page_body("post-a", "draft", None)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    // Only the new move's own automatic row is left.
    assert_eq!(
        all_redirects(&store).await,
        vec![("/other".to_owned(), "/post-a".to_owned())]
    );
}

#[tokio::test]
async fn a_row_stored_without_an_origin_is_automatic_until_an_administrator_edits_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin, editor) = admin_and_editor(dir.path()).await;
    // Rows written before the origin was stored: no `manual` field at all.
    for (from, to) in [("/legacy", "/x"), ("/kept", "/y")] {
        let mut fields: FieldMap = HashMap::new();
        fields.insert("from_path".to_owned(), Value::String(from.to_owned()));
        fields.insert("to_path".to_owned(), Value::String(to.to_owned()));
        fields.insert("status_code".to_owned(), Value::U32(301));
        store
            .create(&TypeName::from(REDIRECT_TYPE), fields)
            .await
            .expect("seed a legacy redirect");
    }
    let (_, json) = do_json(&state, "GET", API, &admin, None).await;
    let kept_id = json["redirects"][0]["id"].as_u64().unwrap();
    assert_eq!(
        listed(&state, &admin).await,
        vec![row("/kept", "/y", "auto"), row("/legacy", "/x", "auto")]
    );

    // An administrator's edit makes `/kept` theirs.
    let (code, json) = do_json(
        &state,
        "PUT",
        &format!("{API}/{kept_id}"),
        &admin,
        Some(serde_json::json!({ "from_path": "/kept", "to_path": "/y" })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(json["redirect"]["origin"], "manual");

    // Content retires the automatic one and is refused at the manual one.
    let page = create_page(&state, &editor, "legacy", None, "draft").await;
    assert_eq!(page_path(&store, page).await, "legacy");
    assert_refused_by_redirect(
        req(
            &state,
            "POST",
            "/admin/api/pages",
            &editor,
            Some(page_body("kept", "draft", None)),
        )
        .await,
        "slug",
        "/kept",
    );
    assert_eq!(
        listed(&state, &admin).await,
        vec![row("/kept", "/y", "manual")]
    );
}

#[tokio::test]
async fn a_move_away_never_overwrites_a_manual_redirect_at_the_old_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin, editor) = admin_and_editor(dir.path()).await;
    // Content and a manual redirect on one path can only come from a write around the admin
    // (a plugin, the CLI); moving the content away keeps the administrator's row as it is.
    let post = seed_post(&store, "held", Status::Draft).await;
    let mut fields: FieldMap = HashMap::new();
    fields.insert("from_path".to_owned(), Value::String("/held".to_owned()));
    fields.insert("to_path".to_owned(), Value::String("/theirs".to_owned()));
    fields.insert("status_code".to_owned(), Value::U32(302));
    fields.insert("manual".to_owned(), Value::Bool(true));
    store
        .create(&TypeName::from(REDIRECT_TYPE), fields)
        .await
        .expect("seed a manual redirect");
    let (code, json) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &editor,
        Some(post_body("free", "draft")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{json}");
    assert_eq!(
        listed(&state, &admin).await,
        vec![row("/held", "/theirs", "manual")]
    );
}
