//! The `/mcp` endpoint itself: bearer auth before any MCP message, the handshake, and
//! the tool list.

use super::*;

#[tokio::test]
async fn no_token_is_401_with_a_bearer_challenge() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    let resp = router(state.clone())
        .oneshot(
            Request::post("/mcp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        resp.headers()[header::WWW_AUTHENTICATE],
        r#"Bearer realm="ferropress""#
    );
}

#[tokio::test]
async fn a_bad_or_revoked_token_is_401_invalid_token() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "administrator").await;
    for bad in [
        "fpat_nope",
        "fpat_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        let (status, _) = rpc(&state, Some(bad), "tools/list", json!({})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{bad}");
    }
    let resp = router(state.clone())
        .oneshot(
            Request::post("/mcp")
                .header(header::AUTHORIZATION, "Bearer fpat_nope")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        resp.headers()[header::WWW_AUTHENTICATE]
            .to_str()
            .unwrap()
            .contains(r#"error="invalid_token""#)
    );

    // Revoked: the token's row is gone, so the next request is refused.
    let (found, _) = api_tokens::find_by_digest(store.as_ref(), &api_token::digest(&token))
        .await
        .unwrap()
        .unwrap();
    api_tokens::revoke(store.as_ref(), found.id).await.unwrap();
    let (status, _) = rpc(&state, Some(&token), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_session_cookie_is_not_a_credential_here() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let cookie = crate::admin::tests::login_cookie(&state, "ann").await;
    let resp = router(state.clone())
        .oneshot(
            Request::post("/mcp")
                .header(header::HOST, "blog.example.test")
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream")
                .body(Body::from(
                    json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn initialize_names_the_site_and_explains_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let (status, body) = rpc(
        &state,
        Some(&token),
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "0" }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let result = &body["result"];
    assert_eq!(result["serverInfo"]["name"], "ferropress");
    assert!(result["capabilities"]["tools"].is_object(), "{result}");
    let instructions = result["instructions"].as_str().unwrap();
    assert!(instructions.contains("Markdown"));
    // What MCP can't do yet is said up front, from the parity table: theme editing, until
    // unit te-mcp adds its tools (and drops this sentence).
    assert_eq!(
        instructions,
        crate::mcp::instructions(crate::mcp::parity::ADMIN_PARITY)
    );
    assert!(
        instructions.ends_with(
            "Not available over MCP yet (a person must do these in the admin): theme-editing."
        ),
        "{instructions}"
    );
    assert!(instructions.contains("add_menu_item"), "{instructions}");
}

#[tokio::test]
async fn tools_list_offers_every_tool_with_an_input_schema() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "subscriber").await;
    let (status, body) = rpc(&state, Some(&token), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tools = body["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for expected in [
        "whoami",
        "list_posts",
        "create_post",
        "publish_post",
        "create_page",
        "upload_media",
        "get_settings",
        "list_widgets",
    ] {
        assert!(
            names.contains(&expected),
            "{expected} missing from {names:?}"
        );
    }
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
    }
}

#[tokio::test]
async fn whoami_is_the_tokens_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "editor").await;
    let me = ok(&state, &token, "whoami", json!({})).await;
    assert_eq!(me["user"]["username"], "ann");
    assert_eq!(me["user"]["role"], "editor");
    assert!(me["timezone"].is_string());
}
