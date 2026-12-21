//! Widgets: config documents (custom-HTML size + sanitizing, schema defaults,
//! replace-not-merge) and the composite GET's `refs`.

use super::*;

#[tokio::test]
async fn oversized_custom_html_is_rejected_pre_sanitize() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let huge = "a".repeat(64 * 1024 + 1);
    let (st, body) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "custom_html",
        None,
        Some(serde_json::json!({ "html": huge })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    // The MESSAGE pins which of the two caps fired: this payload is
    // size-preserved by sanitization (plain "a"s, nothing to strip or
    // entity-encode), so it ALSO exceeds the post-sanitize cap — without this
    // assertion, deleting the pre-sanitize guard entirely would still leave
    // this "_pre_sanitize"-named test green via the post-sanitize one.
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("custom HTML must be at most"),
        "{body}"
    );
}

#[tokio::test]
async fn custom_html_that_expands_past_the_cap_after_sanitizing_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    // Bare `&` entity-encodes to `&amp;` on sanitize (a 5x expansion), so this
    // stays under the 64 KiB PRE-sanitize cap but crosses it AFTER — exactly the
    // "sanitization can expand via entity-encoding" hazard MF17 calls out.
    let raw = "&".repeat(20_000); // 20 KB raw -> up to 100 KB sanitized
    let (st, body) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "custom_html",
        None,
        Some(serde_json::json!({ "html": raw })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    // Symmetric with the pre-sanitize test's message pin — self-verifying
    // that THIS test's intent (the post-sanitize guard) is what actually
    // fired, even though 20,000 raw bytes can never trip the pre-cap anyway.
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("sanitized HTML exceeds"),
        "{body}"
    );
}

#[tokio::test]
async fn custom_html_sanitizer_strips_a_script_and_the_response_matches_the_store() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "custom_html",
        None,
        Some(serde_json::json!({ "html": "<p>hi</p><script>alert(1)</script>" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let html = created["config"]["html"].as_str().unwrap();
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("<p>hi</p>"), "{html}");

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(
        row["config"]["html"], created["config"]["html"],
        "the stored row must match the create response exactly"
    );
}

/// pages/meta declare EMPTY schemas — document-replace over an empty
/// schema must yield an empty stored config and accept an absent OR an explicit
/// empty submitted config without error (never a coerce/validation failure).
#[tokio::test]
async fn empty_schema_kinds_accept_absent_or_empty_config() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    for kind in ["pages", "meta"] {
        let (st, created) = create_widget(&state, &cookie, "sidebar", kind, None, None).await;
        assert_eq!(st, StatusCode::OK, "{kind} (absent config): {created}");
        assert_eq!(created["config"], serde_json::json!({}), "{kind}");

        let (st, created2) = create_widget(
            &state,
            &cookie,
            "sidebar",
            kind,
            None,
            Some(serde_json::json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{kind} (empty config): {created2}");
        assert_eq!(created2["config"], serde_json::json!({}), "{kind}");
    }
}

/// MF11's document-replace contract (F2): stored config := schema defaults
/// OVERLAID WITH the coerced submission — never `coerce_values`' bare merge
/// output, which leaves an absent key at its stored/default value and an
/// unknown key untouched. A partial submission to a MULTI-field kind
/// (`recent_posts`) is the shape that distinguishes the two: replace fills the
/// un-submitted `show_date` in from the schema default; a bare merge would
/// leave it simply absent from the map.
#[tokio::test]
async fn create_document_replaces_a_partial_config_with_defaults_filled_in() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "recent_posts",
        None,
        Some(serde_json::json!({ "count": 9 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(
        created["config"],
        serde_json::json!({ "count": 9, "show_date": false }),
        "the un-submitted show_date must be filled in from the schema default"
    );

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(
        row["config"],
        serde_json::json!({ "count": 9, "show_date": false }),
        "the STORED row must match the create response exactly: {dto}"
    );
}

/// The Categories widget's "Top level only" option: stored as submitted, defaulted off when
/// left out, and refused when it is not a boolean.
#[tokio::test]
async fn categories_top_level_only_is_a_stored_boolean_option() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "categories",
        None,
        Some(serde_json::json!({ "top_level_only": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(
        created["config"],
        serde_json::json!({ "show_counts": false, "top_level_only": true })
    );

    let (st, defaulted) = create_widget(&state, &cookie, "sidebar", "categories", None, None).await;
    assert_eq!(st, StatusCode::OK, "{defaulted}");
    assert_eq!(
        defaulted["config"],
        serde_json::json!({ "show_counts": false, "top_level_only": false })
    );

    let (st, refused) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "categories",
        None,
        Some(serde_json::json!({ "top_level_only": "yes" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{refused}");
}

/// An absent `config` on create (no body key at all) coerces against an EMPTY
/// submitted map, so the stored config is exactly the schema defaults.
#[tokio::test]
async fn create_with_absent_config_stores_exactly_the_schema_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["config"], serde_json::json!({ "content": "" }));
}

/// A GHOST key (one the schema doesn't declare) in the submission must be
/// dropped, never persisted — `coerce_values` already ignores unknown keys,
/// but this pins it through the FULL document-replace path with full-object
/// equality (not a per-key `contains`, which a stray extra key would still
/// pass).
#[tokio::test]
async fn create_drops_a_ghost_key_not_declared_by_the_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "text",
        None,
        Some(serde_json::json!({ "content": "x", "ghost": "y" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(
        created["config"],
        serde_json::json!({ "content": "x" }),
        "a key the schema doesn't declare must not survive — full-object equality, \
         not a per-key contains"
    );
}

/// PUT's config is a document-REPLACE, not a merge: overwriting a widget that
/// currently stores `{"content": "hello"}` with `config: {}` must clear
/// `content` back to its schema default, never preserve the old value.
#[tokio::test]
async fn update_document_replaces_config_rather_than_merging() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "text",
        None,
        Some(serde_json::json!({ "content": "hello" })),
    )
    .await;
    let id = created["id"].as_u64().unwrap();
    assert_eq!(created["config"], serde_json::json!({ "content": "hello" }));

    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(
        updated["config"],
        serde_json::json!({ "content": "" }),
        "an empty config PUT must REPLACE the stored content, not merge over it (leaving \
         \"hello\")"
    );
}

/// MF4's admin half end-to-end: the `nav_menu` kind's `EntityRef("menu")` option
/// list is available even with ZERO nav_menu widgets yet (schema-derived, not
/// row-derived), and a widget referencing a menu round-trips through create.
#[tokio::test]
async fn composite_get_refs_expose_menu_options_for_nav_menu_kind() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String("primary".to_owned()));
    f.insert("name".to_owned(), Value::String("Primary".to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let menu_id = store
        .create(&TypeName::from(ferropress_core::MENU_TYPE), f)
        .await
        .unwrap()
        .0;

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let options = dto["refs"]["entity_options"]["menu"]
        .as_array()
        .expect("menu options are present with zero nav_menu widgets");
    assert!(
        options.iter().any(|o| o["id"].as_u64() == Some(menu_id)),
        "{dto}"
    );

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "nav_menu",
        None,
        Some(serde_json::json!({ "menu": menu_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["config"]["menu"].as_u64(), Some(menu_id));
}

/// The row-derived MediaPicker half of the refs sidecar: an `image` widget's
/// stored `media` id resolves into `refs.media` as `{id, url}` (the Inc-3
/// SPA's thumbnail source); a DANGLING media id (never seeded / since
/// deleted) is simply ABSENT from `refs.media` rather than erroring.
#[tokio::test]
async fn composite_get_refs_expose_media_for_image_kind_and_omit_a_dangling_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let media_id = seed_media(&store, "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90")
        .await
        .0;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        None,
        Some(serde_json::json!({ "media": media_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");

    // A SECOND image widget referencing a media id that was never seeded: the API
    // refuses to save it (the usage index only names media that exists)...
    let dangling_id: u64 = 999999;
    let (st, body) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        None,
        Some(serde_json::json!({ "media": dangling_id })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "config", "{body}");
    // ...but a stored config can still hold one (written by an older release), so
    // plant it the way such data arrives: straight in the store.
    let (st, second) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "image",
        None,
        Some(serde_json::json!({ "media": media_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{second}");
    let patch = FieldMap::from([(
        "config".to_owned(),
        Value::Json(serde_json::json!({ "media": dangling_id })),
    )]);
    store
        .update(
            &TypeName::from(WIDGET_TYPE),
            ObjectId(second["id"].as_u64().unwrap()),
            patch,
        )
        .await
        .unwrap();

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let media_refs = &dto["refs"]["media"];
    let entry = &media_refs[media_id.to_string()];
    assert_eq!(entry["id"].as_u64(), Some(media_id), "{dto}");
    assert_eq!(
        entry["url"].as_str(),
        Some("/media/018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90"),
        "{dto}"
    );
    assert!(
        media_refs.get(dangling_id.to_string()).is_none(),
        "a dangling media id must be ABSENT from refs.media, not erroring: {dto}"
    );
}

/// The Search widget's placeholder: filled in as "Search" when a create omits it, and
/// stored as given otherwise, an empty value (no placeholder) included.
#[tokio::test]
async fn search_widget_placeholder_defaults_and_keeps_an_empty_value() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    for (submitted, stored) in [
        (None, serde_json::json!({"placeholder": "Search"})),
        (
            Some(serde_json::json!({})),
            serde_json::json!({"placeholder": "Search"}),
        ),
        (
            Some(serde_json::json!({"placeholder": ""})),
            serde_json::json!({"placeholder": ""}),
        ),
        (
            Some(serde_json::json!({"placeholder": "Find a post"})),
            serde_json::json!({"placeholder": "Find a post"}),
        ),
    ] {
        let (st, created) = create_widget(
            &state,
            &cookie,
            "sidebar",
            "search",
            None,
            submitted.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{submitted:?}: {created}");
        assert_eq!(created["config"], stored, "{submitted:?}");
    }

    let (st, _) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "search",
        None,
        Some(serde_json::json!({"placeholder": 3})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "a placeholder must be a string"
    );
}
