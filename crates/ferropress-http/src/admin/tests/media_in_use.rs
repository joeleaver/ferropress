//! Uses held as plain data — a site setting, a plugin setting, a widget config —
//! block a media delete as surely as a featured-image link does: no store cascade
//! reaches them, so the usage scan must.

use ferropress_render_form::{
    ControlKind, Field, FormSchema, FormSection, PluginCatalog, PluginDescriptor,
};

use super::media_library::{cookie_for, upload};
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

/// A plugin whose settings form has one `MediaPicker` (`badge`).
struct BadgeCatalog;

impl PluginCatalog for BadgeCatalog {
    fn plugins(&self) -> Vec<PluginDescriptor> {
        vec![PluginDescriptor {
            id: "badges".to_owned(),
            name: "Badges".to_owned(),
            has_settings: true,
        }]
    }

    fn settings_schema(&self, id: &str) -> Option<FormSchema> {
        (id == "badges").then(|| FormSchema {
            sections: vec![FormSection {
                id: "look".to_owned(),
                title: "Look".to_owned(),
                help: None,
                fields: vec![Field {
                    key: "badge".to_owned(),
                    label: "Badge image".to_owned(),
                    help: None,
                    default: serde_json::Value::Null,
                    widget: ControlKind::MediaPicker,
                    visible_when: None,
                }],
            }],
        })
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
