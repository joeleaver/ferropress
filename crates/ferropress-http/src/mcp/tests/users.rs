//! Profile and Users tools end to end: an Administrator manages accounts, lower
//! roles are refused, the admin's guards hold, and no password passes through.

use super::*;
use crate::admin::tests::do_login;

/// The `list_users` row for `username`.
async fn listed(state: &AppState, token: &str, username: &str) -> Value {
    let list = ok(state, token, "list_users", json!({})).await;
    list["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == username)
        .cloned()
        .unwrap_or_else(|| panic!("{username} is not listed: {list}"))
}

#[tokio::test]
async fn an_administrator_creates_promotes_and_deletes_a_user_with_reassignment() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "jane", "administrator").await;
    let jane = listed(&state, &admin, "jane").await["id"].as_u64().unwrap();

    let created = ok(
        &state,
        &admin,
        "create_user",
        json!({ "username": "ed", "display_name": "Ed Itor", "email": "ed@example.test", "role": "editor" }),
    )
    .await;
    let ed = created["user"]["id"].as_u64().unwrap();
    assert_eq!(created["user"]["role"], "editor");
    assert_eq!(created["user"]["password_set"], false);
    // The author address comes from the display name, never the username.
    assert_eq!(created["user"]["author_slug"], "ed-itor");
    assert!(created["user"].get("password_hash").is_none());
    // No password: the account can't sign in, whatever is tried.
    for guess in ["", "hunter2hunter2"] {
        let (status, _, _) = do_login(&state, "ed", guess).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    // A password argument is not part of the tool: it is refused, nothing is made.
    let (_, body) = rpc(
        &state,
        Some(&admin),
        "tools/call",
        json!({ "name": "create_user", "arguments": {
            "username": "pw", "email": "pw@example.test", "role": "author", "password": "secret-secret"
        } }),
    )
    .await;
    assert!(
        body.get("error").is_some() || body["result"]["isError"] == true,
        "a password argument must be refused: {body}"
    );
    let list = ok(&state, &admin, "list_users", json!({})).await;
    assert!(!list.to_string().contains("\"pw\""), "{list}");

    // Nor does any other user tool take a password: it is refused, not ignored.
    let (_, body) = rpc(
        &state,
        Some(&admin),
        "tools/call",
        json!({ "name": "update_user", "arguments": { "id": ed, "password": "secret-secret" } }),
    )
    .await;
    assert!(
        body.get("error").is_some() || body["result"]["isError"] == true,
        "a password argument must be refused: {body}"
    );
    assert_eq!(listed(&state, &admin, "ed").await["password_set"], false);

    let changed = ok(
        &state,
        &admin,
        "update_user",
        json!({ "id": ed, "role": "author", "display_name": "Ed" }),
    )
    .await;
    assert_eq!(changed["user"]["role"], "author");
    assert_eq!(changed["user"]["display_name"], "Ed");
    assert_eq!(
        changed["user"]["author_slug"], "ed-itor",
        "a rename keeps the author address"
    );

    // Ed authors a post; deleting Ed needs an heir, then the post is Jane's.
    let ed_token = {
        let minted = api_token::mint();
        api_tokens::issue(
            store.as_ref(),
            ferropress_core::value::ObjectId(ed),
            "test",
            &minted.digest,
            &minted.hint,
            now_millis(),
        )
        .await
        .unwrap();
        minted.secret
    };
    ok(
        &state,
        &ed_token,
        "create_post",
        json!({ "title": "Ed's post", "markdown": "Hello." }),
    )
    .await;
    assert_eq!(listed(&state, &admin, "ed").await["posts"], 1);

    let (is_error, answer) = call(&state, &admin, "delete_user", json!({ "id": ed })).await;
    assert!(is_error);
    assert_eq!(answer["error"], "conflict");
    assert_eq!(answer["field"], "reassign_to");
    assert!(answer["message"].as_str().unwrap().contains("1 post"));

    let deleted = ok(
        &state,
        &admin,
        "delete_user",
        json!({ "id": ed, "reassign_to": jane }),
    )
    .await;
    assert_eq!(deleted["deleted"], ed);
    let list = ok(&state, &admin, "list_users", json!({})).await;
    assert_eq!(list["users"].as_array().unwrap().len(), 1);
    assert_eq!(list["users"][0]["posts"], 1, "the post is now Jane's");
    // Ed's token died with Ed.
    let (status, _) = rpc(&state, Some(&ed_token), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn lower_roles_cannot_list_create_change_or_delete_users() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "jane", "administrator").await;
    let jane = listed(&state, &admin, "jane").await["id"].as_u64().unwrap();
    for (slug, role) in [("ed", "editor"), ("ann", "author")] {
        let token = token_for(&store, slug, role).await;
        let me = listed(&state, &admin, slug).await["id"].as_u64().unwrap();
        assert_eq!(
            refused(&state, &token, "list_users", json!({})).await,
            "forbidden"
        );
        assert_eq!(
            refused(
                &state,
                &token,
                "create_user",
                json!({ "username": "x", "email": "x@example.test", "role": "administrator" })
            )
            .await,
            "forbidden"
        );
        // Not even to promote themselves.
        for id in [me, jane] {
            assert_eq!(
                refused(
                    &state,
                    &token,
                    "update_user",
                    json!({ "id": id, "role": "administrator" })
                )
                .await,
                "forbidden"
            );
        }
        assert_eq!(
            refused(&state, &token, "delete_user", json!({ "id": jane })).await,
            "forbidden"
        );
        assert_eq!(listed(&state, &admin, slug).await["role"], role);
    }
    assert_eq!(
        listed(&state, &admin, "jane").await["role"],
        "administrator"
    );
}

#[tokio::test]
async fn the_admin_guards_hold_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "jane", "administrator").await;
    let jane = listed(&state, &admin, "jane").await["id"].as_u64().unwrap();

    // Your own role and account are off limits (and so the last Administrator stays).
    let (is_error, answer) = call(
        &state,
        &admin,
        "update_user",
        json!({ "id": jane, "role": "editor" }),
    )
    .await;
    assert!(is_error);
    assert_eq!(
        (answer["error"].as_str(), answer["field"].as_str()),
        (Some("invalid_input"), Some("role"))
    );
    assert_eq!(
        refused(&state, &admin, "delete_user", json!({ "id": jane })).await,
        "invalid_input"
    );

    // A demoted Administrator loses the Users tools at once: Kim demotes Jane, and
    // Jane's token can no longer demote Kim back.
    let other = token_for(&store, "kim", "administrator").await;
    let kim = listed(&state, &admin, "kim").await["id"].as_u64().unwrap();
    ok(
        &state,
        &other,
        "update_user",
        json!({ "id": jane, "role": "editor" }),
    )
    .await;
    assert_eq!(
        refused(
            &state,
            &admin,
            "update_user",
            json!({ "id": kim, "role": "editor" })
        )
        .await,
        "forbidden",
        "Jane is an Editor now"
    );
    assert_eq!(listed(&state, &other, "kim").await["role"], "administrator");

    // Not found, invalid input, conflict.
    assert_eq!(
        refused(
            &state,
            &other,
            "update_user",
            json!({ "id": 999_999, "display_name": "X" })
        )
        .await,
        "not_found"
    );
    let (is_error, answer) = call(
        &state,
        &other,
        "create_user",
        json!({ "username": "bob", "email": "not-an-email", "role": "author" }),
    )
    .await;
    assert!(is_error);
    assert_eq!(
        (answer["error"].as_str(), answer["field"].as_str()),
        (Some("invalid_input"), Some("email"))
    );
    let (is_error, answer) = call(
        &state,
        &other,
        "create_user",
        json!({ "username": "jane", "email": "j2@example.test", "role": "author" }),
    )
    .await;
    assert!(is_error);
    assert_eq!(
        (answer["error"].as_str(), answer["field"].as_str()),
        (Some("conflict"), Some("username"))
    );
    let (is_error, answer) = call(
        &state,
        &other,
        "delete_user",
        json!({ "id": jane, "reassign_to": jane }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["field"], "reassign_to");
}

#[tokio::test]
async fn anyone_changes_their_own_display_name() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "sam", "subscriber").await;
    let me = ok(
        &state,
        &token,
        "update_profile",
        json!({ "display_name": "Sam Q" }),
    )
    .await;
    assert_eq!(me["user"]["display_name"], "Sam Q");
    assert_eq!(me["user"]["role"], "subscriber");
    let who = ok(&state, &token, "whoami", json!({})).await;
    assert_eq!(who["user"]["display_name"], "Sam Q");
    let (is_error, answer) = call(
        &state,
        &token,
        "update_profile",
        json!({ "display_name": "  " }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["field"], "display_name");
}

/// An account made without a display name bylines as its username, so its first author
/// address is the login's slug form; the first rename, by an Administrator or by the
/// account itself, re-makes it from the new name, so the login never outlives the byline
/// that showed it. A later rename keeps the address.
#[tokio::test]
async fn a_rename_takes_the_login_out_of_the_author_address() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "jane", "administrator").await;

    let kit = ok(
        &state,
        &admin,
        "create_user",
        json!({ "username": "kit", "email": "kit@example.test", "role": "author" }),
    )
    .await;
    assert_eq!(kit["user"]["display_name"], "kit");
    assert_eq!(kit["user"]["author_slug"], "kit");
    let kit = kit["user"]["id"].as_u64().unwrap();
    let renamed = ok(
        &state,
        &admin,
        "update_user",
        json!({ "id": kit, "display_name": "Kit Marlowe" }),
    )
    .await;
    assert_eq!(renamed["user"]["author_slug"], "kit-marlowe");
    let again = ok(
        &state,
        &admin,
        "update_user",
        json!({ "id": kit, "display_name": "Kit M." }),
    )
    .await;
    assert_eq!(
        again["user"]["author_slug"], "kit-marlowe",
        "an address made from a chosen name is kept"
    );

    let sam = ok(
        &state,
        &admin,
        "create_user",
        json!({ "username": "sam.spade", "email": "sam@example.test", "role": "author" }),
    )
    .await;
    assert_eq!(sam["user"]["author_slug"], "sam-spade");
    let sam_token = token_of(
        &store,
        ferropress_core::value::ObjectId(sam["user"]["id"].as_u64().unwrap()),
    )
    .await;
    ok(
        &state,
        &sam_token,
        "update_profile",
        json!({ "display_name": "Samuel" }),
    )
    .await;
    assert_eq!(
        listed(&state, &admin, "sam.spade").await["author_slug"],
        "samuel"
    );
}

/// Whether calling `tool` with `args` was refused, as a protocol error (bad
/// arguments) or a tool error.
async fn rejected(state: &AppState, token: &str, tool: &str, args: Value) -> bool {
    let (_, body) = rpc(
        state,
        Some(token),
        "tools/call",
        json!({ "name": tool, "arguments": args }),
    )
    .await;
    body.get("error").is_some() || body["result"]["isError"] == true
}

#[tokio::test]
async fn every_user_tool_refuses_unknown_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let admin = token_for(&store, "jane", "administrator").await;
    let sam = token_for(&store, "sam", "subscriber").await;
    let sam_id = listed(&state, &admin, "sam").await["id"].as_u64().unwrap();

    assert!(
        rejected(
            &state,
            &sam,
            "update_profile",
            json!({ "display_name": "Sam", "password": "secret-secret" })
        )
        .await
    );
    assert_eq!(
        listed(&state, &admin, "sam").await["display_name"],
        "User sam"
    );
    // A stray field must not let a delete through.
    assert!(
        rejected(
            &state,
            &admin,
            "delete_user",
            json!({ "id": sam_id, "force": true })
        )
        .await
    );
    listed(&state, &admin, "sam").await;
}

#[tokio::test]
async fn no_tool_touches_passwords_or_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state) = boot(dir.path());
    for name in crate::mcp::tool_names(state) {
        for word in ["password", "token"] {
            assert!(!name.contains(word), "{name} looks like a credential tool");
        }
    }
}
