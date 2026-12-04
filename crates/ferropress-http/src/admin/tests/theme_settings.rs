//! Theme options (GET/PUT /admin/api/appearance/settings and /admin/api/themes/{id}/settings —
//! ManageSettings): the options a theme's `theme.toml` declares, validated strictly on write.

use super::*;

/// Write a valid on-disk theme `aurora` declaring one option of each type.
fn write_aurora(themes: &Path) {
    let d = themes.join("aurora");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("theme.toml"),
        r#"id = "aurora"
name = "Aurora"

[settings.home_full_posts]
type = "integer"
label = "Posts shown in full"
default = 2
min = 0
max = 10

[settings.layout]
type = "select"
label = "Layout"
default = "wide"
options = [{ value = "wide", label = "Wide" }, { value = "narrow", label = "Narrow" }]

[settings.show_dates]
type = "boolean"
label = "Show dates"
default = true

[settings.footer_note]
type = "text"
label = "Footer note"
default = ""
max_length = 20
"#,
    )
    .unwrap();
    std::fs::write(
        d.join("base.html"),
        "<!doctype html><title>{{ page_title }}</title>{% block main %}{% endblock %}",
    )
    .unwrap();
    for (name, body) in [
        ("single.html", "{{ body | safe }}"),
        ("home.html", "OPTION=[{{ theme_settings.home_full_posts }}]"),
        ("page-wide.html", "{{ body | safe }}"),
    ] {
        std::fs::write(
            d.join(name),
            format!("{{% extends \"base.html\" %}}{{% block main %}}{body}{{% endblock %}}"),
        )
        .unwrap();
    }
}

/// Boot an admin app whose live theme is the on-disk `aurora`.
pub(crate) fn boot_with_aurora(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let themes = dir.join("themes");
    write_aurora(&themes);
    let theme = ferropress_serve::ThemeHandle::new(
        ferropress_serve::ThemeRegistry::load_dir(&themes),
        "aurora",
    )
    .expect("theme handle");
    let (store, state) = boot(dir);
    (store, AppState { theme, ..state })
}

const ACTIVE: &str = "/admin/api/appearance/settings";
const BY_ID: &str = "/admin/api/themes/aurora/settings";

#[tokio::test]
async fn get_returns_the_declared_options_with_their_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    for uri in [ACTIVE, BY_ID] {
        let (status, body) = send(&state, "GET", uri, &cookie, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(body["theme"], "aurora");
        assert_eq!(body["label"], "Aurora");
        let keys: Vec<&str> = body["schema"]["sections"][0]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["key"].as_str().unwrap())
            .collect();
        assert_eq!(
            keys,
            ["home_full_posts", "layout", "show_dates", "footer_note"]
        );
        assert_eq!(body["values"]["home_full_posts"], 2);
        assert_eq!(body["values"]["layout"], "wide");
        assert_eq!(body["values"]["show_dates"], true);
        assert_eq!(body["values"]["footer_note"], "");
    }
}

#[tokio::test]
async fn put_persists_under_the_themes_own_prefix_and_get_reflects_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // `5.0`: the admin's number field sends every number as a float.
    let sent = serde_json::json!({
        "home_full_posts": 5.0,
        "layout": "narrow",
        "show_dates": false,
        "footer_note": "Thanks",
    });
    let values = serde_json::json!({
        "home_full_posts": 5,
        "layout": "narrow",
        "show_dates": false,
        "footer_note": "Thanks",
    });
    let (status, body) = send(
        &state,
        "PUT",
        ACTIVE,
        &cookie,
        Some(serde_json::json!({ "values": sent })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"], values);

    // Re-read through the by-id route: the same values.
    let (_, body) = send(&state, "GET", BY_ID, &cookie, None).await;
    assert_eq!(body["values"], values);

    // Stored as `theme.aurora.<key>` rows, JSON-encoded.
    let stored = ferropress_serve::load_theme_values(&store).await.unwrap();
    assert_eq!(stored["theme.aurora.home_full_posts"], 5);
    assert_eq!(stored["theme.aurora.layout"], "narrow");
    assert_eq!(stored.len(), 4, "{stored:?}");
}

#[tokio::test]
async fn an_invalid_value_is_refused_and_nothing_is_written() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    for (bad, why) in [
        (serde_json::json!({ "home_full_posts": 11 }), "above max"),
        (serde_json::json!({ "home_full_posts": -1 }), "below min"),
        (
            serde_json::json!({ "home_full_posts": 2.5 }),
            "not an integer",
        ),
        (serde_json::json!({ "home_full_posts": "3" }), "a string"),
        (serde_json::json!({ "layout": "huge" }), "unlisted choice"),
        (serde_json::json!({ "show_dates": "yes" }), "not a boolean"),
        (
            serde_json::json!({ "footer_note": "x".repeat(21) }),
            "too long",
        ),
        (serde_json::json!({ "colour": "red" }), "undeclared key"),
        // All-or-nothing: one bad key sinks the valid one beside it.
        (
            serde_json::json!({ "layout": "narrow", "home_full_posts": 99 }),
            "mixed",
        ),
    ] {
        let (status, body) = send(
            &state,
            "PUT",
            BY_ID,
            &cookie,
            Some(serde_json::json!({ "values": bad })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{why}: {body}");
    }
    let stored = ferropress_serve::load_theme_values(&store).await.unwrap();
    assert!(stored.is_empty(), "nothing persisted: {stored:?}");
}

#[tokio::test]
async fn an_unknown_theme_is_not_found() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let uri = "/admin/api/themes/nope/settings";
    let (status, _) = send(&state, "GET", uri, &cookie, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &state,
        "PUT",
        uri,
        &cookie,
        Some(serde_json::json!({ "values": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_theme_without_options_has_an_empty_form() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path()); // the built-in default theme
    let cookie = admin_cookie(&state, &store).await;

    let (status, body) = send(&state, "GET", ACTIVE, &cookie, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"], serde_json::json!({}));
}

#[tokio::test]
async fn a_non_admin_is_forbidden() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    seed_user(&store, "eddie", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "eddie").await;

    let (status, _) = send(&state, "GET", ACTIVE, &cookie, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &state,
        "PUT",
        BY_ID,
        &cookie,
        Some(serde_json::json!({ "values": { "home_full_posts": 3 } })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let stored = ferropress_serve::load_theme_values(&store).await.unwrap();
    assert!(stored.is_empty(), "{stored:?}");
}

#[tokio::test]
async fn saved_lists_what_the_owner_saved_and_reset_removes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // Nothing saved: every value is a default.
    let (_, body) = send(&state, "GET", ACTIVE, &cookie, None).await;
    assert_eq!(body["saved"], serde_json::json!([]));
    assert_eq!(body["values"]["home_full_posts"], 2);

    // Saving the default's own value still counts as saved: that is the point of `saved`.
    let (status, body) = send(
        &state,
        "PUT",
        BY_ID,
        &cookie,
        Some(serde_json::json!({ "values": { "layout": "narrow", "home_full_posts": 2 } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["saved"],
        serde_json::json!(["home_full_posts", "layout"]),
        "declaration order"
    );
    let (_, body) = send(&state, "GET", ACTIVE, &cookie, None).await;
    assert_eq!(
        body["saved"],
        serde_json::json!(["home_full_posts", "layout"])
    );
    assert_eq!(
        body["values"]["show_dates"], true,
        "a defaulted key is not listed"
    );

    // Reset one, and reset one never saved (a no-op): the default is back and the key gone.
    let (status, body) = send(
        &state,
        "PUT",
        ACTIVE,
        &cookie,
        Some(serde_json::json!({ "reset": ["layout", "show_dates"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["saved"], serde_json::json!(["home_full_posts"]));
    assert_eq!(body["values"]["layout"], "wide");
    let stored = ferropress_serve::load_theme_values(&store).await.unwrap();
    assert!(!stored.contains_key("theme.aurora.layout"), "{stored:?}");
    assert_eq!(stored.len(), 1, "{stored:?}");
}

#[tokio::test]
async fn a_bad_reset_is_refused_and_nothing_is_written() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let (status, _) = send(
        &state,
        "PUT",
        BY_ID,
        &cookie,
        Some(serde_json::json!({ "values": { "layout": "narrow" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    for (bad, why) in [
        (
            serde_json::json!({ "values": { "home_full_posts": 3 }, "reset": ["colour"] }),
            "undeclared key",
        ),
        (
            serde_json::json!({ "values": { "layout": "wide" }, "reset": ["layout"] }),
            "set and reset",
        ),
    ] {
        let (status, body) = send(&state, "PUT", BY_ID, &cookie, Some(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{why}: {body}");
    }
    let stored = ferropress_serve::load_theme_values(&store).await.unwrap();
    assert_eq!(stored.len(), 1, "only the first save: {stored:?}");
    assert_eq!(stored["theme.aurora.layout"], "narrow");
}

#[tokio::test]
async fn a_misspelt_field_is_refused_not_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_aurora(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let (status, body) = send(
        &state,
        "PUT",
        ACTIVE,
        &cookie,
        Some(serde_json::json!({ "resets": ["layout"] })),
    )
    .await;
    assert!(status.is_client_error(), "{status}: {body}");
}
