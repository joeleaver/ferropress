//! The admin Forms API over HTTP: who may use it, the form lifecycle (with where a form
//! shows), the inbox and its export.

use super::*;

use axum::body::Body;
use axum::http::{Request, header};
use ferropress_serve::forms::submissions::{SeedSubmission, Verdict, seed_submission};
use tower::ServiceExt;

pub(crate) fn contact_body() -> serde_json::Value {
    serde_json::json!({"schema_version": 1, "blocks": [
        {"uid": "e", "kind": {"type": "form_field", "name": "email", "label": "Your email",
            "required": true, "control": {"type": "email"}}},
        {"uid": "m", "kind": {"type": "form_field", "name": "message", "label": "Message",
            "control": {"type": "textarea"}}},
        {"uid": "s", "kind": {"type": "form_submit", "label": "Send"}}
    ]})
}

async fn create_contact(state: &AppState, cookie: &str) -> serde_json::Value {
    let (st, form) = send(
        state,
        "POST",
        "/admin/api/forms",
        cookie,
        Some(serde_json::json!({"title": "Contact", "body": contact_body()})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{form}");
    form
}

#[tokio::test]
async fn an_author_may_only_list_forms_to_embed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let admin = admin_cookie(&state, &store).await;
    let form = create_contact(&state, &admin).await;
    seed_user(&store, "al", "hunter2hunter2", "author").await;
    let author = login_cookie(&state, "al").await;
    for (method, uri) in [
        ("GET", "/admin/api/forms".to_owned()),
        (
            "GET",
            format!("/admin/api/forms/{}", form["uuid"].as_str().unwrap()),
        ),
        ("GET", "/admin/api/form-submissions".to_owned()),
    ] {
        let (st, _) = send(&state, method, &uri, &author, None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let (st, list) = send(&state, "GET", "/admin/api/forms/embeddable", &author, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["forms"][0]["uuid"], form["uuid"]);
    assert_eq!(list["forms"][0]["trashed"], false);
}

#[tokio::test]
async fn a_form_is_saved_trashed_and_deleted_only_once_nothing_embeds_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let admin = admin_cookie(&state, &store).await;
    let form = create_contact(&state, &admin).await;
    let uuid = form["uuid"].as_str().unwrap().to_owned();
    assert_eq!(form["status"], "open");
    assert_eq!(form["columns"][0]["label"], "Your email");

    // A stale rev is a 409 on `rev`; a body that breaks a rule a 400 in its own words.
    let (st, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/forms/{uuid}"),
        &admin,
        Some(serde_json::json!({"rev": 99, "title": "X"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["field"], "rev", "{body}");
    let (st, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/forms/{uuid}"),
        &admin,
        Some(serde_json::json!({"rev": 1, "body": {"schema_version": 1, "blocks": []}})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    let (st, saved) = send(
        &state,
        "PUT",
        &format!("/admin/api/forms/{uuid}"),
        &admin,
        Some(serde_json::json!({"rev": 1, "title": "Say hello", "status": "closed"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(
        (saved["rev"].as_u64(), saved["status"].as_str()),
        (Some(2), Some("closed"))
    );
    assert_eq!(saved["definition_version"], 1, "no field changed");

    // Embedded in a post: listed there, and the permanent delete is refused.
    let post = seed_post(&store, "embeds", Status::Draft).await;
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &admin,
        Some(post_save_body(
            "embeds",
            serde_json::json!({"block_tree": {"schema_version": 1, "blocks": [
                {"uid": "e", "kind": {"type": "form_embed", "form": uuid}}
            ]}}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, list) = send(&state, "GET", "/admin/api/forms", &admin, None).await;
    assert_eq!(list["forms"][0]["embedded_in"][0]["kind"], "post", "{list}");
    assert_eq!(list["forms"][0]["embedded_in"][0]["id"], post.0);

    let (st, _) = send(
        &state,
        "POST",
        &format!("/admin/api/forms/{uuid}/trash"),
        &admin,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, trash) = send(&state, "GET", "/admin/api/forms/trash", &admin, None).await;
    assert_eq!(trash["forms"][0]["uuid"], uuid.as_str());
    let (st, body) = send(
        &state,
        "DELETE",
        &format!("/admin/api/forms/{uuid}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(
        body.to_string().contains(&format!("post #{}", post.0)),
        "{body}"
    );

    // A copy has no submissions and can go for good once trashed.
    let (st, copy) = send(
        &state,
        "POST",
        &format!("/admin/api/forms/{uuid}/restore"),
        &admin,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{copy}");
    let (st, copy) = send(
        &state,
        "POST",
        &format!("/admin/api/forms/{uuid}/duplicate"),
        &admin,
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{copy}");
    assert_eq!(copy["title"], "Say hello (copy)");
    let copy_uuid = copy["uuid"].as_str().unwrap();
    let path = format!("/admin/api/forms/{copy_uuid}");
    let (st, _) = send(&state, "DELETE", &path, &admin, None).await;
    assert_eq!(st, StatusCode::CONFLICT, "only from the trash");
    send(&state, "POST", &format!("{path}/trash"), &admin, None).await;
    let (st, gone) = send(&state, "DELETE", &path, &admin, None).await;
    assert_eq!(st, StatusCode::OK, "{gone}");
    assert_eq!(gone["submissions_deleted"], 0);
    let (st, _) = send(&state, "GET", &path, &admin, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_inbox_lists_marks_exports_and_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let admin = admin_cookie(&state, &store).await;
    let form = create_contact(&state, &admin).await;
    let uuid = form["uuid"].as_str().unwrap();
    let mut spam = SeedSubmission::new(
        serde_json::json!({"email": "bot@spam.test", "message": "=cmd()"}),
        2_000,
    );
    spam.verdict = Verdict::Spam;
    seed_submission(store.as_ref(), uuid, spam).await.unwrap();
    let ann = seed_submission(
        store.as_ref(),
        uuid,
        SeedSubmission::new(
            serde_json::json!({"email": "ann@example.org", "message": "Hi"}),
            1_000,
        ),
    )
    .await
    .unwrap();

    let (st, page) = send(
        &state,
        "GET",
        &format!("/admin/api/form-submissions?form={uuid}&limit=1"),
        &admin,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page}");
    assert_eq!(page["submissions"][0]["values"]["email"], "bot@spam.test");
    assert_eq!(page["submissions"][0]["form"]["title"], "Contact");
    assert_eq!(page["columns"][1]["name"], "message");
    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, next) = send(
        &state,
        "GET",
        &format!("/admin/api/form-submissions?form={uuid}&limit=1&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    assert_eq!(next["submissions"][0]["uuid"], ann.uuid.as_str());
    let (_, found) = send(
        &state,
        "GET",
        "/admin/api/form-submissions?q=ANN%40example.org&verdict=ok",
        &admin,
        None,
    )
    .await;
    assert_eq!(found["submissions"].as_array().unwrap().len(), 1, "{found}");
    let (st, bad) = send(
        &state,
        "GET",
        "/admin/api/form-submissions?from=yesterday",
        &admin,
        None,
    )
    .await;
    assert_eq!(
        (st, bad["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("from"))
    );

    let (st, opened) = send(
        &state,
        "GET",
        &format!("/admin/api/form-submissions/{}", ann.uuid),
        &admin,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(opened["fields"][0]["label"], "Your email");
    assert_eq!(opened["fields"][0]["value"], "ann@example.org");
    let (_, marked) = send(
        &state,
        "POST",
        "/admin/api/form-submissions/mark",
        &admin,
        Some(serde_json::json!({"uuids": [ann.uuid], "mark": "read"})),
    )
    .await;
    assert_eq!(marked["changed"], 1);

    // The export is a download, formulas defused.
    let resp = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/admin/api/form-submissions/export?format=csv&form={uuid}"
                ))
                .header(header::COOKIE, &admin)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE],
        "text/csv; charset=utf-8"
    );
    assert_eq!(
        resp.headers()[header::CONTENT_DISPOSITION],
        format!("attachment; filename=\"form-{uuid}-submissions.csv\"").as_str()
    );
    let csv = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        csv.starts_with(
            "\"Submitted\",\"Verdict\",\"Read\",\"Source\",\"Your email\",\"Message\"\r\n"
        ),
        "{csv}"
    );
    assert!(csv.contains("\"'=cmd()\""), "{csv}");

    let (st, deleted) = send(
        &state,
        "POST",
        "/admin/api/form-submissions/delete",
        &admin,
        Some(serde_json::json!({"filter": {"form": uuid, "verdict": "spam"}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], 1);
    let (st, _) = send(
        &state,
        "POST",
        "/admin/api/form-submissions/delete",
        &admin,
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}
