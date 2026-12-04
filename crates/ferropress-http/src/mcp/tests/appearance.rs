//! A theme's own options over MCP (`get_theme_settings`, `update_theme_settings`): the same
//! service, validation and `saved` list the admin's Appearance screen uses.

use super::*;
use crate::admin::tests::theme_settings::boot_with_aurora;

#[tokio::test]
async fn an_administrator_reads_saves_and_resets_a_themes_options() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(dir.path());
    let admin = token_for(&store, "ada", "administrator").await;

    // The active theme, with no options saved: every value is the default.
    let before = ok(&state, &admin, "get_theme_settings", json!({})).await;
    assert_eq!(before["theme"], "aurora");
    assert_eq!(before["values"]["home_full_posts"], 2);
    assert_eq!(before["saved"], json!([]));
    assert!(before["schema"]["sections"].is_array());

    let saved = ok(
        &state,
        &admin,
        "update_theme_settings",
        json!({ "theme": "aurora", "values": { "home_full_posts": 7, "layout": "narrow" } }),
    )
    .await;
    assert_eq!(saved["values"]["home_full_posts"], 7);
    assert_eq!(saved["saved"], json!(["home_full_posts", "layout"]));

    // Visible where a person looks: the admin API...
    let cookie = crate::admin::tests::admin_cookie(&state, &store).await;
    let (_, body) = crate::admin::tests::send(
        &state,
        "GET",
        "/admin/api/appearance/settings",
        &cookie,
        None,
    )
    .await;
    assert_eq!(body["values"]["home_full_posts"], 7);
    assert_eq!(body["saved"], json!(["home_full_posts", "layout"]));
    // ...and the public site, once the theme takes the stored values (what the regen loop
    // does on this `Setting` change; `theme_settings_e2e` drives the real loop).
    let (_, home) = public_get(&state, "/").await;
    assert!(
        home.contains("OPTION=[2]"),
        "the default until applied: {home}"
    );
    let values = ferropress_serve::load_theme_values(&store).await.unwrap();
    state.theme.apply("aurora", values);
    let (status, home) = public_get(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(home.contains("OPTION=[7]"), "home shows the option: {home}");

    let reset = ok(
        &state,
        &admin,
        "update_theme_settings",
        json!({ "reset": ["home_full_posts"] }),
    )
    .await;
    assert_eq!(reset["values"]["home_full_posts"], 2, "the default again");
    assert_eq!(reset["saved"], json!(["layout"]));
}

#[tokio::test]
async fn bad_options_unknown_themes_and_lower_roles_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(dir.path());
    let admin = token_for(&store, "ada", "administrator").await;
    let editor = token_for(&store, "eddie", "editor").await;

    for (args, why) in [
        (json!({ "values": { "home_full_posts": 11 } }), "above max"),
        (json!({ "values": { "layout": "huge" } }), "unlisted choice"),
        (json!({ "values": { "colour": "red" } }), "undeclared key"),
        (json!({ "reset": ["colour"] }), "undeclared reset"),
        (
            json!({ "values": { "layout": "wide" }, "reset": ["layout"] }),
            "set and reset",
        ),
    ] {
        assert_eq!(
            refused(&state, &admin, "update_theme_settings", args).await,
            "invalid_input",
            "{why}"
        );
    }
    assert!(
        ferropress_serve::load_theme_values(&store)
            .await
            .unwrap()
            .is_empty(),
        "nothing written"
    );

    assert_eq!(
        refused(
            &state,
            &admin,
            "get_theme_settings",
            json!({ "theme": "nope" })
        )
        .await,
        "not_found"
    );
    assert_eq!(
        refused(
            &state,
            &admin,
            "update_theme_settings",
            json!({ "theme": "nope", "values": {} })
        )
        .await,
        "not_found"
    );
    assert_eq!(
        refused(&state, &editor, "get_theme_settings", json!({})).await,
        "forbidden"
    );
    assert_eq!(
        refused(
            &state,
            &editor,
            "update_theme_settings",
            json!({ "values": { "home_full_posts": 3 } })
        )
        .await,
        "forbidden"
    );
}

#[tokio::test]
async fn a_misspelt_argument_is_refused_not_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(dir.path());
    let admin = token_for(&store, "ada", "administrator").await;
    let (status, body) = rpc(
        &state,
        Some(&admin),
        "tools/call",
        json!({ "name": "update_theme_settings", "arguments": { "resets": ["layout"] } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // rmcp answers arguments that don't fit the schema with a tool error naming the field.
    assert_eq!(
        body["result"]["isError"], true,
        "a misspelt argument must not succeed: {body}"
    );
    let text = body["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("unknown field `resets`"), "{text}");
}
