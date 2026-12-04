//! Redirect tools end to end: the admin Redirects service's rules, as tool errors an agent
//! can read. (That a redirect written here is served on the public site is proved against
//! a live site, with its regen loop, in `crate::tests::redirect_mcp`.)

use super::*;

/// Call a tool that must be refused; return `(error kind, field)`.
async fn refusal(state: &AppState, token: &str, tool: &str, args: Value) -> (String, String) {
    let (is_error, answer) = call(state, token, tool, args).await;
    assert!(is_error, "{tool} should have been refused: {answer}");
    assert!(
        answer["message"].as_str().is_some_and(|m| !m.is_empty()),
        "a refusal says why: {answer}"
    );
    (
        answer["error"].as_str().unwrap_or_default().to_owned(),
        answer["field"].as_str().unwrap_or_default().to_owned(),
    )
}

fn kind(error: &str, field: &str) -> (String, String) {
    (error.to_owned(), field.to_owned())
}

#[tokio::test]
async fn redirects_are_created_listed_partly_updated_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;

    let made = ok(
        &state,
        &admin,
        "create_redirect",
        json!({ "from_path": "/old-post/", "to_path": "/new-post" }),
    )
    .await;
    assert_eq!(
        made["from_path"], "/old-post",
        "stored without the trailing /"
    );
    assert_eq!(made["to_path"], "/new-post");
    assert_eq!(made["status_code"], 301, "the default");
    assert_eq!(made["origin"], "manual");
    let id = made["id"].as_u64().unwrap();

    let listed = ok(&state, &admin, "list_redirects", json!({})).await;
    assert_eq!(listed["redirects"].as_array().unwrap().len(), 1);
    assert_eq!(listed["redirects"][0], made);

    // Only the status: the paths are kept.
    let temp = ok(
        &state,
        &admin,
        "update_redirect",
        json!({ "id": id, "status_code": 307 }),
    )
    .await;
    assert_eq!(
        (&temp["from_path"], &temp["to_path"], &temp["status_code"]),
        (&json!("/old-post"), &json!("/new-post"), &json!(307))
    );
    // Only the destination: the source and status are kept.
    let away = ok(
        &state,
        &admin,
        "update_redirect",
        json!({ "id": id, "to_path": "https://example.com/elsewhere?src=old#top" }),
    )
    .await;
    assert_eq!(
        (&away["from_path"], &away["to_path"], &away["status_code"]),
        (
            &json!("/old-post"),
            &json!("https://example.com/elsewhere?src=old#top"),
            &json!(307)
        )
    );

    let deleted = ok(&state, &admin, "delete_redirect", json!({ "id": id })).await;
    assert_eq!(deleted["deleted"], id);
    let listed = ok(&state, &admin, "list_redirects", json!({})).await;
    assert_eq!(listed["redirects"], json!([]));
    assert_eq!(
        refused(&state, &admin, "delete_redirect", json!({ "id": id })).await,
        "not_found"
    );
    assert_eq!(
        refused(
            &state,
            &admin,
            "update_redirect",
            json!({ "id": id, "status_code": 302 })
        )
        .await,
        "not_found"
    );
}

/// A path is stored and listed in the escaped form; updating another field keeps it exactly
/// (a literal `/a%41`, listed `/a%2541`, must not become `/aA`), and a path sent back exactly
/// as listed is the same path (a space, `?` or `#` in it is listed escaped, so it isn't
/// refused as typed bare). Issue #82's case, over MCP.
#[tokio::test]
async fn a_partial_update_keeps_an_escaped_path_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    for (from, to, listed_from, listed_to) in [
        ("/a%2541", "/b%2542?q=1", "/a%2541", "/b%2542?q=1"),
        (
            "/my%20old%20page/",
            "/new%20page",
            "/my%20old%20page",
            "/new%20page",
        ),
        ("/what%3fand%23", "/x%3Fy", "/what%3Fand%23", "/x%3Fy"),
        ("/caf%C3%A9", "/th\u{e9}#top", "/caf\u{e9}", "/th\u{e9}#top"),
    ] {
        let made = ok(
            &state,
            &admin,
            "create_redirect",
            json!({ "from_path": from, "to_path": to }),
        )
        .await;
        assert_eq!(
            (&made["from_path"], &made["to_path"]),
            (&json!(listed_from), &json!(listed_to))
        );
        let after = ok(
            &state,
            &admin,
            "update_redirect",
            json!({ "id": made["id"], "status_code": 308 }),
        )
        .await;
        assert_eq!(
            (
                &after["from_path"],
                &after["to_path"],
                &after["status_code"]
            ),
            (&json!(listed_from), &json!(listed_to), &json!(308))
        );
        let resent = ok(
            &state,
            &admin,
            "update_redirect",
            json!({ "id": made["id"], "from_path": after["from_path"], "to_path": after["to_path"] }),
        )
        .await;
        assert_eq!(
            (&resent["from_path"], &resent["to_path"]),
            (&json!(listed_from), &json!(listed_to)),
            "sent back as listed"
        );
    }
}

/// Issue #83 over MCP: `/x` → `/x%3Fy` is accepted (it points at the path `/x?y`); a
/// redirect from that path back to `/x` is the loop, however its escape is written.
#[tokio::test]
async fn an_escaped_question_mark_is_a_path_not_a_loop() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let made = ok(
        &state,
        &admin,
        "create_redirect",
        json!({ "from_path": "/x", "to_path": "/x%3Fy" }),
    )
    .await;
    assert_eq!(made["to_path"], "/x%3Fy");
    for back in ["/x%3Fy", "/x%3fy/"] {
        assert_eq!(
            refusal(
                &state,
                &admin,
                "create_redirect",
                json!({ "from_path": back, "to_path": "/x" })
            )
            .await,
            kind("invalid_input", "to_path"),
            "{back}"
        );
    }
}

#[tokio::test]
async fn redirects_are_an_administrators() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let editor = token_for(&store, "eve", "editor").await;
    let made = ok(
        &state,
        &admin,
        "create_redirect",
        json!({ "from_path": "/old", "to_path": "/new" }),
    )
    .await;
    let id = made["id"].clone();

    for (tool, args) in [
        ("list_redirects", json!({})),
        (
            "create_redirect",
            json!({ "from_path": "/x", "to_path": "/y" }),
        ),
        ("update_redirect", json!({ "id": id, "to_path": "/hijack" })),
        ("delete_redirect", json!({ "id": id })),
    ] {
        assert_eq!(
            refused(&state, &editor, tool, args).await,
            "forbidden",
            "{tool}"
        );
    }
    let listed = ok(&state, &admin, "list_redirects", json!({})).await;
    assert_eq!(listed["redirects"], json!([made]), "nothing changed");
}

#[tokio::test]
async fn each_rule_is_refused_naming_its_field() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let create = |from: &str, to: &str, status: Option<u32>| json!({ "from_path": from, "to_path": to, "status_code": status });

    // The shape of each field.
    for (args, want) in [
        (
            create("/old?x=1", "/new", None),
            kind("invalid_input", "from_path"),
        ),
        (
            create("https://elsewhere.example/old", "/new", None),
            kind("invalid_input", "from_path"),
        ),
        (
            create("/", "/new", None),
            kind("invalid_input", "from_path"),
        ),
        (
            create("/old", "javascript:alert(1)", None),
            kind("invalid_input", "to_path"),
        ),
        (
            create("/old", "//elsewhere.example/x", None),
            kind("invalid_input", "to_path"),
        ),
        (
            create("/old", "/new", Some(303)),
            kind("invalid_input", "status_code"),
        ),
        // To itself.
        (
            create("/old", "/old/", None),
            kind("invalid_input", "to_path"),
        ),
        // A path the site answers itself.
        (
            create("/feed.xml", "/new", None),
            kind("invalid_input", "from_path"),
        ),
    ] {
        assert_eq!(
            refusal(&state, &admin, "create_redirect", args.clone()).await,
            want,
            "{args}"
        );
    }

    // A post or page (in any status) at the source: it would be hidden.
    ok(
        &state,
        &admin,
        "create_page",
        json!({ "title": "About", "markdown": "Us." }),
    )
    .await;
    assert_eq!(
        refusal(
            &state,
            &admin,
            "create_redirect",
            create("/about", "/new", None)
        )
        .await,
        kind("conflict", "from_path")
    );

    // Another redirect already starts there, and a chain back to its start.
    let a = ok(&state, &admin, "create_redirect", create("/a", "/b", None)).await;
    let b = ok(&state, &admin, "create_redirect", create("/b", "/c", None)).await;
    assert_eq!(
        refusal(&state, &admin, "create_redirect", create("/a/", "/z", None)).await,
        kind("conflict", "from_path")
    );
    assert_eq!(
        refusal(&state, &admin, "create_redirect", create("/c", "/a", None)).await,
        kind("invalid_input", "to_path"),
        "/c → /a → /b → /c"
    );
    // The same rules hold for an update: onto another's source, or closing a loop.
    assert_eq!(
        refusal(
            &state,
            &admin,
            "update_redirect",
            json!({ "id": b["id"], "from_path": "/a" })
        )
        .await,
        kind("conflict", "from_path")
    );
    assert_eq!(
        refusal(
            &state,
            &admin,
            "update_redirect",
            json!({ "id": b["id"], "to_path": "/a" })
        )
        .await,
        kind("invalid_input", "to_path"),
        "/b → /a → /b"
    );
    assert_eq!(
        refusal(
            &state,
            &admin,
            "update_redirect",
            json!({ "id": a["id"], "status_code": 200 })
        )
        .await,
        kind("invalid_input", "status_code")
    );

    // An update that changes nothing.
    assert_eq!(
        refusal(&state, &admin, "update_redirect", json!({ "id": a["id"] })).await,
        kind("invalid_input", "")
    );

    // Nothing a refusal touched was written.
    let listed = ok(&state, &admin, "list_redirects", json!({})).await;
    assert_eq!(listed["redirects"], json!([a, b]));
}

/// A redirect recorded when content moved is "auto"; changing it here makes it the
/// administrator's ("manual"), as the admin's edit does.
#[tokio::test]
async fn an_automatic_redirect_becomes_manual_once_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "root", "administrator").await;
    let page = ok(
        &state,
        &admin,
        "create_page",
        json!({ "title": "Team", "status": "published", "markdown": "Us." }),
    )
    .await;
    ok(
        &state,
        &admin,
        "update_page",
        json!({ "id": page["id"], "slug": "people" }),
    )
    .await;

    let listed = ok(&state, &admin, "list_redirects", json!({})).await;
    let auto = &listed["redirects"][0];
    assert_eq!(
        (&auto["from_path"], &auto["to_path"], &auto["origin"]),
        (&json!("/team"), &json!("/people"), &json!("auto")),
        "{listed}"
    );
    let changed = ok(
        &state,
        &admin,
        "update_redirect",
        json!({ "id": auto["id"], "status_code": 302 }),
    )
    .await;
    assert_eq!(
        (
            &changed["from_path"],
            &changed["to_path"],
            &changed["status_code"],
            &changed["origin"]
        ),
        (
            &json!("/team"),
            &json!("/people"),
            &json!(302),
            &json!("manual")
        )
    );
}
