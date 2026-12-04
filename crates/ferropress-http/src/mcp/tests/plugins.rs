//! The plugin tools, against a fake plugin catalog (so no built wasm is needed).

use axum::http::StatusCode;
use serde_json::json;

use crate::admin::tests::login_cookie;
use crate::admin::tests::plugin_config::boot_with_plugins;

use super::{admin_get, ok, refused, token_for};

#[tokio::test]
async fn plugins_are_listed_and_configured_by_an_administrator() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(dir.path());
    let admin = token_for(&store, "root", "administrator").await;

    let listed = ok(&state, &admin, "list_plugins", json!({})).await;
    assert_eq!(
        listed["plugins"],
        json!([
            { "id": "demo", "name": "Demo", "has_settings": true },
            { "id": "plain", "name": "Plain", "has_settings": false },
        ])
    );

    let before = ok(
        &state,
        &admin,
        "get_plugin_settings",
        json!({ "id": "demo" }),
    )
    .await;
    assert_eq!(before["values"], json!({ "variant": "info", "count": 3 }));
    assert!(before["schema"]["sections"].is_array());

    // The same validation as the admin: a number is clamped, an unknown key dropped.
    let saved = ok(
        &state,
        &admin,
        "update_plugin_settings",
        json!({ "id": "demo", "values": { "variant": "warn", "count": 99, "evil.key": "x" } }),
    )
    .await;
    assert_eq!(saved["values"], json!({ "variant": "warn", "count": 10 }));

    // A person in the admin sees what the agent saved.
    let cookie = login_cookie(&state, "root").await;
    let (status, text) = admin_get(&state, "/admin/api/plugins/demo/settings", &cookie).await;
    let admin_view: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(admin_view["values"], saved["values"]);
}

#[tokio::test]
async fn plugin_tools_refuse_what_the_admin_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_plugins(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let editor = token_for(&store, "eve", "editor").await;

    // Plugins are an Administrator's: an Editor can't even list them.
    for (tool, args) in [
        ("list_plugins", json!({})),
        ("get_plugin_settings", json!({ "id": "demo" })),
        (
            "update_plugin_settings",
            json!({ "id": "demo", "values": { "variant": "warn" } }),
        ),
    ] {
        assert_eq!(
            refused(&state, &editor, tool, args).await,
            "forbidden",
            "{tool}"
        );
    }

    // Unknown plugins, and plugins with no settings form, don't exist here.
    for id in ["nope", "plain"] {
        assert_eq!(
            refused(&state, &admin, "get_plugin_settings", json!({ "id": id })).await,
            "not_found"
        );
        assert_eq!(
            refused(
                &state,
                &admin,
                "update_plugin_settings",
                json!({ "id": id, "values": { "variant": "warn" } })
            )
            .await,
            "not_found"
        );
    }

    // A value outside the choice list is refused, and nothing is saved.
    assert_eq!(
        refused(
            &state,
            &admin,
            "update_plugin_settings",
            json!({ "id": "demo", "values": { "variant": "bogus", "count": 5 } })
        )
        .await,
        "invalid_input"
    );
    let after = ok(
        &state,
        &admin,
        "get_plugin_settings",
        json!({ "id": "demo" }),
    )
    .await;
    assert_eq!(after["values"], json!({ "variant": "info", "count": 3 }));
}
