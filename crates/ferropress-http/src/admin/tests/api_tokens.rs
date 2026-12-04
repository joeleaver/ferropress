//! The API-token contract: any role mints, lists and revokes its OWN tokens from the
//! Profile; the secret is shown once and never stored; a token authenticates as its
//! owner with the owner's role as stored at request time; revoking, or deleting the
//! owner, ends it at once; a token can't manage tokens.

use super::*;
use crate::admin::AdminError;
use crate::admin::api_tokens::service;
use ferropress_core::role::Role;

const TOKENS: &str = "/admin/api/profile/tokens";

/// Mint a token through the route; return (its id, its secret).
async fn mint(state: &AppState, cookie: &str, name: &str) -> (u64, String) {
    let (status, body) = req(
        state,
        "POST",
        TOKENS,
        cookie,
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "mint: {body}");
    let id = body["token"]["id"].as_u64().expect("token id");
    let secret = body["secret"].as_str().expect("secret").to_owned();
    (id, secret)
}

#[tokio::test]
async fn a_minted_token_is_listed_without_its_secret_and_authenticates_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    let cookie = login_cookie(&state, "ann").await;

    let (id, secret) = mint(&state, &cookie, "  laptop agent ").await;
    assert!(secret.starts_with("fpat_"), "{secret}");

    let (status, body) = req(&state, "GET", TOKENS, &cookie, None).await;
    assert_eq!(status, StatusCode::OK);
    let tokens = body["tokens"].as_array().unwrap();
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0]["id"], id);
    assert_eq!(tokens[0]["name"], "laptop agent", "the name is trimmed");
    assert!(secret.starts_with(tokens[0]["hint"].as_str().unwrap().trim_end_matches('…')));
    assert!(tokens[0]["last_used_at"].is_null());
    assert!(
        !body.to_string().contains(&secret[10..]),
        "the list never carries the secret"
    );

    let caller = service::authenticate(&state, &secret).await.expect("auth");
    assert_eq!(caller.id, ann);
    assert_eq!(caller.role, Role::Author);
    assert_eq!(caller.username, "ann");

    let (_, body) = req(&state, "GET", TOKENS, &cookie, None).await;
    assert!(
        body["tokens"][0]["last_used_at"].is_i64(),
        "a use is recorded: {body}"
    );
}

#[tokio::test]
async fn a_revoked_token_stops_working_and_only_its_owner_can_revoke_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "boss", "hunter2hunter2", "administrator").await;
    let ann = login_cookie(&state, "ann").await;
    let boss = login_cookie(&state, "boss").await;
    let (id, secret) = mint(&state, &ann, "ci").await;

    // Not even an administrator revokes, or sees, someone else's token: 404.
    let uri = format!("{TOKENS}/{id}");
    let (status, _) = req(&state, "DELETE", &uri, &boss, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, body) = req(&state, "GET", TOKENS, &boss, None).await;
    assert_eq!(body["tokens"].as_array().unwrap().len(), 0);
    assert!(service::authenticate(&state, &secret).await.is_ok());

    let (status, _) = req(&state, "DELETE", &uri, &ann, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(matches!(
        service::authenticate(&state, &secret).await,
        Err(AdminError::Unauthorized)
    ));
    let (status, _) = req(&state, "DELETE", &uri, &ann, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "already gone");
    let (status, _) = req(&state, "DELETE", &format!("{TOKENS}/999999"), &ann, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_token_carries_its_owners_role_as_stored_now_and_dies_with_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ann").await;
    let (_, secret) = mint(&state, &cookie, "agent").await;
    assert_eq!(
        service::authenticate(&state, &secret).await.unwrap().role,
        Role::Editor
    );

    let users = TypeName::from(ferropress_core::USER_TYPE);
    let demote = HashMap::from([("role".to_owned(), Value::String("contributor".to_owned()))]);
    store.update(&users, ann, demote).await.unwrap();
    assert_eq!(
        service::authenticate(&state, &secret).await.unwrap().role,
        Role::Contributor,
        "a demotion takes effect on the next request"
    );

    store.delete(&users, ann).await.unwrap();
    assert!(matches!(
        service::authenticate(&state, &secret).await,
        Err(AdminError::Unauthorized)
    ));
}

#[tokio::test]
async fn malformed_and_unknown_tokens_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    for bad in [
        "",
        "fpat_short",
        "not-a-token",
        // Well-formed, never minted.
        "fpat_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        assert!(
            matches!(
                service::authenticate(&state, bad).await,
                Err(AdminError::Unauthorized)
            ),
            "{bad:?}"
        );
    }
}

#[tokio::test]
async fn token_routes_take_a_session_not_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let cookie = login_cookie(&state, "ann").await;
    let (_, secret) = mint(&state, &cookie, "agent").await;

    // A bearer token is not a session: it can't list or mint tokens.
    for method in ["GET", "POST"] {
        let request = Request::builder()
            .method(method)
            .uri(TOKENS)
            .header(header::AUTHORIZATION, format!("Bearer {secret}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"name":"escalate"}"#))
            .unwrap();
        let resp = router(state.clone()).oneshot(request).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{method}");
    }
}

#[tokio::test]
async fn names_are_validated_and_holdings_are_capped() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "ann", "hunter2hunter2", "subscriber").await;
    let cookie = login_cookie(&state, "ann").await;

    for name in ["   ", &"x".repeat(101)] {
        let (status, body) = req(
            &state,
            "POST",
            TOKENS,
            &cookie,
            Some(serde_json::json!({ "name": name })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["field"], "name");
    }

    for n in 0..ferropress_core::api_tokens::MAX_TOKENS_PER_USER {
        mint(&state, &cookie, &format!("t{n}")).await;
    }
    let (status, _) = req(
        &state,
        "POST",
        TOKENS,
        &cookie,
        Some(serde_json::json!({ "name": "one too many" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}
