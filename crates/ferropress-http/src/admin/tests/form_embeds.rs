//! A post save that embeds a form the store can't give it (missing, or in the trash) is
//! refused before any of the save is written: its featured image included.

use super::*;

use ferropress_core::forms::FORM_TYPE;

fn body_embedding(form: &str) -> serde_json::Value {
    serde_json::json!({"schema_version": 1, "blocks": [
        {"uid": "e", "kind": {"type": "form_embed", "form": form}}
    ]})
}

#[tokio::test]
async fn an_unavailable_form_embed_refuses_the_whole_save() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let ed = login_cookie(&state, "ed").await;
    let post = seed_post(&store, "embeds", Status::Draft).await;
    let a = seed_media(&store, "media-a").await;
    let b = seed_media(&store, "media-b").await;
    let (st, _) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ed,
        Some(post_save_body(
            "embeds",
            serde_json::json!({"featured_media": a.0}),
        )),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let trashed = "0123abcd-0000-7000-8000-000000000001";
    store
        .create(
            &TypeName::from(FORM_TYPE),
            HashMap::from([
                ("uuid".to_owned(), Value::String(trashed.to_owned())),
                ("trashed_at".to_owned(), Value::DateTime(1)),
            ]),
        )
        .await
        .unwrap();
    for form in ["0123abcd-0000-7000-8000-00000000ffff", trashed] {
        let (st, body) = do_json(
            &state,
            "PUT",
            &format!("/admin/api/posts/{}", post.0),
            &ed,
            Some(post_save_body(
                "embeds",
                serde_json::json!({
                    "featured_media": b.0,
                    "title": "Changed",
                    "block_tree": body_embedding(form),
                }),
            )),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.to_string().contains("no such form"), "{body}");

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
            "the refused save wrote none of itself: {detail}"
        );
        assert_eq!(detail["title"], "Title embeds", "{detail}");
    }
}
