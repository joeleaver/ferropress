//! Uses held as plain data — a site setting, a plugin setting, a widget config, an image
//! or custom block, a social image — block a media delete as surely as a featured-image
//! link does. The usage scan names them; the store's usage index refuses the delete
//! (`crate::admin::media_holders`), and the boot reconcile indexes content written before
//! the index existed.

use ferropress_core::error::CoreError;
use ferropress_core::media_usage::{HolderKind, current_set, row_key, setting_key};

use super::media_library::{cookie_for, upload};
use super::media_race::BadgeCatalog;
use super::*;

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

/// A plugin setting holding the id is listed by name and blocks delete; once the
/// setting is cleared the delete goes through.
#[tokio::test]
async fn media_delete_is_refused_while_a_plugin_setting_uses_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let state = state.with_plugin_catalog(Arc::new(BadgeCatalog));
    let cookie = admin_cookie(&state, &store).await;
    let (badge, _) = upload(&state, &cookie, "badge.png", "").await;

    let (st, body) = do_put_plugin_settings(
        &state,
        "badges",
        &cookie,
        serde_json::json!({ "badge": badge }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    let uri = format!("/admin/api/media/{badge}");
    let (st, detail) = do_json(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    let usage = detail["usage"].as_array().expect("usage list");
    assert_eq!(usage.len(), 1, "{detail}");
    assert_eq!(usage[0]["kind"], "setting");
    assert_eq!(usage[0]["entity"], "plugin");
    assert_eq!(usage[0]["label"], "Badges \u{203a} Badge image");

    let (st, body) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("Badges"), "{body}");

    let (st, body) = do_put_plugin_settings(
        &state,
        "badges",
        &cookie,
        serde_json::json!({ "badge": null }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{body}");
}

/// An image the editor couldn't map to the library (pasted from outside: `media: ""`) and
/// a plugin block whose `fp_media` holds no media token name no media: the post saves, as
/// it did before the usage index, and no usage set lists anything for it.
#[tokio::test]
async fn an_image_naming_no_media_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let post = seed_post(&store, "pasted", Status::Draft).await;
    let tree = BlockTree::from_blocks(vec![
        Block {
            uid: "01J0000000000000000000IMGE".to_owned(),
            kind: BlockKind::image(String::new(), "pasted".to_owned()),
            children: Vec::new(),
            style: None,
        },
        Block {
            uid: "01J0000000000000000000CUST".to_owned(),
            kind: BlockKind::Custom {
                plugin: "decks".to_owned(),
                name: "slides".to_owned(),
                data: serde_json::json!({ "fp_media": ["", "https://example.com/a.png"] }),
            },
            children: Vec::new(),
            style: None,
        },
    ]);
    let body = post_save_body(
        "pasted",
        serde_json::json!({ "block_tree": tree.to_json_value().unwrap() }),
    );
    let uri = format!("/admin/api/posts/{}", post.0);
    let (st, body) = do_json(&state, "PUT", &uri, &cookie, Some(body)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (_, saved) = do_json(&state, "GET", &uri, &cookie, None).await;
    assert!(
        saved["block_tree"].to_string().contains("example.com"),
        "{saved}"
    );
}

/// Content written before the usage index existed (straight into the store, as an older
/// release left it) is indexed by the boot reconcile: after it, the store itself refuses
/// to delete each image, and the library names each use, the social image included.
#[tokio::test]
async fn the_boot_reconcile_indexes_content_written_before_the_index() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let (inline, inline_uuid) = upload(&state, &cookie, "inline.png", "").await;
    let (block, block_uuid) = upload(&state, &cookie, "block.png", "").await;
    let (social, _) = upload(&state, &cookie, "social.png", "").await;
    let (logo, _) = upload(&state, &cookie, "logo.png", "").await;

    let tree = BlockTree::from_blocks(vec![
        Block {
            uid: "01J0000000000000000000IMGE".to_owned(),
            kind: BlockKind::image(inline_uuid, String::new()),
            children: Vec::new(),
            style: None,
        },
        Block {
            uid: "01J0000000000000000000CUST".to_owned(),
            kind: BlockKind::Custom {
                plugin: "decks".to_owned(),
                name: "slides".to_owned(),
                data: serde_json::json!({ "fp_media": [block_uuid] }),
            },
            children: Vec::new(),
            style: None,
        },
    ]);
    let post = seed_post(&store, "legacy", Status::Draft).await;
    let patch = FieldMap::from([
        (
            "block_tree".to_owned(),
            Value::Json(tree.to_json_value().unwrap()),
        ),
        (
            "seo".to_owned(),
            Value::Json(serde_json::json!({ "og_image_media_id": social })),
        ),
    ]);
    store
        .update(&TypeName::from(POST_TYPE), post, patch)
        .await
        .unwrap();
    store
        .create(
            &TypeName::from(SETTING_TYPE),
            FieldMap::from([
                ("key".to_owned(), Value::String("site.logo".to_owned())),
                ("value".to_owned(), Value::String(logo.to_string())),
            ]),
        )
        .await
        .unwrap();
    assert!(
        current_set(store.as_ref(), &row_key(HolderKind::Post, post))
            .await
            .unwrap()
            .is_none(),
        "nothing indexed yet"
    );

    let report = crate::admin::reconcile_media_usage(&state).await.unwrap();
    assert_eq!(report.rewritten, 2, "the post and the logo: {report:?}");
    for (id, kind) in [
        (inline, "inline"),
        (block, "block"),
        (social, "social_image"),
        (logo, "setting"),
    ] {
        match store
            .delete(&TypeName::from(MEDIA_TYPE), ObjectId(id))
            .await
        {
            Err(CoreError::DeleteDenied { by_type, .. }) => assert_eq!(by_type, "MediaUsage"),
            other => panic!("{kind}: expected the index to refuse, got {other:?}"),
        }
        let uri = format!("/admin/api/media/{id}");
        let (_, detail) = do_json(&state, "GET", &uri, &cookie, None).await;
        assert_eq!(detail["usage"][0]["kind"], kind, "{detail}");
    }
    assert!(
        current_set(store.as_ref(), &setting_key("site.logo"))
            .await
            .unwrap()
            .is_some()
    );

    let again = crate::admin::reconcile_media_usage(&state).await.unwrap();
    assert_eq!(again, Default::default(), "an index in line is only read");
}

/// The index can list a use no holder makes any more, when what a field means changed
/// since it was saved: here a plugin that picked media in a setting is gone. The library
/// finds no use, the store refuses the delete, and the delete settles that holder's set
/// and goes through.
#[tokio::test]
async fn a_delete_the_index_alone_refuses_settles_the_stale_set_and_goes_through() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let with_plugin = state.clone().with_plugin_catalog(Arc::new(BadgeCatalog));
    let cookie = admin_cookie(&with_plugin, &store).await;
    let (badge, _) = upload(&with_plugin, &cookie, "badge.png", "").await;
    let (st, body) = do_put_plugin_settings(
        &with_plugin,
        "badges",
        &cookie,
        serde_json::json!({ "badge": badge }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // The same site without the plugin: its setting row stays, but nothing reads it.
    let uri = format!("/admin/api/media/{badge}");
    let (_, detail) = do_json(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(detail["usage"], serde_json::json!([]), "{detail}");
    let (st, body) = do_json(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{body}");
}
