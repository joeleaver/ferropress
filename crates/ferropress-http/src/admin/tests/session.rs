//! The admin session through the real extractor: revocation (demotion, deletion,
//! logout, password change), token validity (expiry, signing key, legacy tokens
//! without a session generation), `Cookie` header parsing, and the exact cookie
//! the login and logout responses set.

use super::*;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ferropress_auth::{SessionClaims, token};
use ferropress_core::session::{SESSION_GEN_FIELD, set_password_hash};

const PASSWORD: &str = "hunter2hunter2";

/// The status of an authenticated GET.
async fn status_of(state: &AppState, uri: &str, cookie: &str) -> StatusCode {
    do_json(state, "GET", uri, cookie, None).await.0
}

/// A `Cookie` header carrying a token minted directly for `user` at `session_gen`,
/// issued at `issued_ms`, signed with `key`.
fn minted_cookie(user: ObjectId, session_gen: u64, issued_ms: i64, key: &SigningKey) -> String {
    let claims = SessionClaims::new(user.0, session_gen, issued_ms, TTL_MS);
    format!("fp_session={}", token::mint(&claims, key))
}

fn test_key() -> SigningKey {
    SigningKey::derive_from_secret(SECRET)
}

/// Overwrite one field of a user row, as an administrator changing it would.
async fn set_user_field(store: &Arc<dyn RhypeStore>, user: ObjectId, field: &str, value: Value) {
    let patch = HashMap::from([(field.to_owned(), value)]);
    store
        .update(&TypeName::from(USER_TYPE), user, patch)
        .await
        .expect("update user");
}

/// POST /admin/api/logout with `cookie`; returns (status, Set-Cookie).
async fn logout(state: &AppState, cookie: &str) -> (StatusCode, String) {
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/logout")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let set_cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    (resp.status(), set_cookie)
}

// ---------------------------------------------------------------------------
// Revocation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_demoted_user_has_the_new_role_on_the_next_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ed = seed_user(&store, "ed", PASSWORD, "editor").await;
    let cookie = login_cookie(&state, "ed").await;
    assert_eq!(
        status_of(&state, "/admin/api/posts", &cookie).await,
        StatusCode::OK
    );

    set_user_field(&store, ed, "role", Value::String("subscriber".to_owned())).await;

    assert_eq!(
        status_of(&state, "/admin/api/posts", &cookie).await,
        StatusCode::FORBIDDEN,
        "the same cookie must carry the demoted role, not the one at login"
    );
    let (status, me) = do_json(&state, "GET", "/admin/api/me", &cookie, None).await;
    assert_eq!(status, StatusCode::OK, "a demotion is not a logout");
    assert_eq!(me["user"]["role"], "subscriber");
}

#[tokio::test]
async fn a_promoted_user_gains_the_new_role_on_the_next_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let sam = seed_user(&store, "sam", PASSWORD, "subscriber").await;
    let cookie = login_cookie(&state, "sam").await;
    assert_eq!(
        status_of(&state, "/admin/api/posts", &cookie).await,
        StatusCode::FORBIDDEN
    );

    set_user_field(&store, sam, "role", Value::String("editor".to_owned())).await;

    assert_eq!(
        status_of(&state, "/admin/api/posts", &cookie).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_deleted_users_cookie_is_401_everywhere() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;
    let cookie = login_cookie(&state, "jane").await;

    store
        .delete(&TypeName::from(USER_TYPE), jane)
        .await
        .expect("delete user");

    for uri in ["/admin/api/posts", "/admin/api/me", "/admin/api/settings"] {
        let (status, body) = do_json(&state, "GET", uri, &cookie, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "GET {uri}");
        assert_eq!(body, serde_json::json!({ "error": "not signed in" }));
    }
}

#[tokio::test]
async fn logout_revokes_the_cookie_and_every_other_session_of_that_user() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", PASSWORD, "administrator").await;
    seed_user(&store, "other", PASSWORD, "administrator").await;
    let laptop = login_cookie(&state, "jane").await;
    let phone = login_cookie(&state, "jane").await;
    let someone_else = login_cookie(&state, "other").await;

    let (status, _) = logout(&state, &laptop).await;
    assert_eq!(status, StatusCode::OK);

    assert_eq!(
        status_of(&state, "/admin/api/me", &laptop).await,
        StatusCode::UNAUTHORIZED,
        "a logged-out cookie replayed (stolen, or a stale tab) must not work"
    );
    assert_eq!(
        status_of(&state, "/admin/api/me", &phone).await,
        StatusCode::UNAUTHORIZED,
        "logout ends every session of the user"
    );
    assert_eq!(
        status_of(&state, "/admin/api/me", &someone_else).await,
        StatusCode::OK,
        "another user's session is untouched"
    );

    // Signing in again works, with a fresh cookie.
    let again = login_cookie(&state, "jane").await;
    assert_eq!(
        status_of(&state, "/admin/api/me", &again).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn logout_without_a_valid_session_still_clears_the_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", PASSWORD, "administrator").await;
    let cookie = login_cookie(&state, "jane").await;

    for sent in ["", "fp_session=garbage"] {
        let (status, set_cookie) = logout(&state, sent).await;
        assert_eq!(status, StatusCode::OK, "cookie {sent:?}");
        assert_eq!(
            set_cookie,
            "fp_session=; HttpOnly; SameSite=Strict; Path=/admin; Max-Age=0"
        );
    }
    assert_eq!(
        status_of(&state, "/admin/api/me", &cookie).await,
        StatusCode::OK,
        "an anonymous logout must not revoke anyone's session"
    );
}

#[tokio::test]
async fn a_password_change_revokes_every_old_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;
    let first = login_cookie(&state, "jane").await;
    let second = login_cookie(&state, "jane").await;

    let new_hash = crate::test_hash::seeded_hash("a-brand-new-password");
    set_password_hash(store.as_ref(), jane, new_hash)
        .await
        .expect("change password");

    for cookie in [&first, &second] {
        assert_eq!(
            status_of(&state, "/admin/api/posts", cookie).await,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, _, _) = do_login(&state, "jane", PASSWORD).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the old password is gone");
    let (status, cookie, _) = do_login(&state, "jane", "a-brand-new-password").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        status_of(&state, "/admin/api/posts", &session_pair(&cookie.unwrap())).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_current_cookie_keeps_working_across_requests_and_profile_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;
    let cookie = login_cookie(&state, "jane").await;

    for _ in 0..3 {
        assert_eq!(
            status_of(&state, "/admin/api/posts", &cookie).await,
            StatusCode::OK
        );
    }
    // Editing the profile is not a revocation.
    set_user_field(&store, jane, "display_name", Value::String("Jane D".into())).await;
    let (status, me) = do_json(&state, "GET", "/admin/api/me", &cookie, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["user"]["display_name"], "Jane D");
    assert_eq!(me["user"]["username"], "jane");
    assert_eq!(me["user"]["id"], jane.0);
}

#[tokio::test]
async fn a_token_must_carry_the_stored_session_generation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;
    let now = now_millis();

    // A row with no stored generation is generation 0.
    let gen0 = minted_cookie(jane, 0, now, &test_key());
    assert_eq!(
        status_of(&state, "/admin/api/me", &gen0).await,
        StatusCode::OK
    );
    let gen1 = minted_cookie(jane, 1, now, &test_key());
    assert_eq!(
        status_of(&state, "/admin/api/me", &gen1).await,
        StatusCode::UNAUTHORIZED
    );

    set_user_field(&store, jane, SESSION_GEN_FIELD, Value::U64(1)).await;
    assert_eq!(
        status_of(&state, "/admin/api/me", &gen0).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status_of(&state, "/admin/api/me", &gen1).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_legacy_token_without_a_session_generation_is_401() {
    use hmac::{Hmac, Mac};

    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;

    // The pre-revocation token shape: role inside, no `session_gen`, correctly
    // signed with the live key. Such cookies must force a fresh login.
    let now = now_millis();
    let payload = serde_json::json!({
        "sub": jane.0, "role": "administrator", "iat": now, "exp": now + TTL_MS,
    });
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload.to_string());
    let key_bytes: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(SECRET.as_bytes()).into();
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&key_bytes).unwrap();
    mac.update(payload_b64.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    let legacy = format!("fp_session={payload_b64}.{sig}");

    // Control: the same hand-signing, with a generation added, is accepted, so the
    // 401 below is the missing generation and not a signing mistake.
    let current = serde_json::json!({
        "sub": jane.0, "session_gen": 0, "iat": now, "exp": now + TTL_MS,
    });
    let current_b64 = URL_SAFE_NO_PAD.encode(current.to_string());
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&key_bytes).unwrap();
    mac.update(current_b64.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    let control = format!("fp_session={current_b64}.{sig}");
    assert_eq!(
        status_of(&state, "/admin/api/me", &control).await,
        StatusCode::OK
    );

    assert_eq!(
        status_of(&state, "/admin/api/me", &legacy).await,
        StatusCode::UNAUTHORIZED
    );
}

// ---------------------------------------------------------------------------
// Token validity
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_expired_token_is_401() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;
    let now = now_millis();

    let fresh = minted_cookie(jane, 0, now, &test_key());
    assert_eq!(
        status_of(&state, "/admin/api/me", &fresh).await,
        StatusCode::OK
    );
    // Issued one TTL plus a minute ago: expired a minute ago.
    let expired = minted_cookie(jane, 0, now - TTL_MS - 60_000, &test_key());
    assert_eq!(
        status_of(&state, "/admin/api/me", &expired).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_token_signed_with_another_key_is_401() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", PASSWORD, "administrator").await;

    let other_key = SigningKey::derive_from_secret("some-other-sites-secret");
    let forged = minted_cookie(jane, 0, now_millis(), &other_key);
    assert_eq!(
        status_of(&state, "/admin/api/posts", &forged).await,
        StatusCode::UNAUTHORIZED
    );
}

// ---------------------------------------------------------------------------
// Cookie header parsing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_session_is_found_among_other_cookies() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", PASSWORD, "administrator").await;
    let pair = login_cookie(&state, "jane").await;
    let token = pair
        .strip_prefix("fp_session=")
        .expect("an fp_session pair");

    // One header, several cookies, in either position and with loose spacing.
    for header_value in [
        format!("theme=dark; {pair}; _ga=GA1.2.3"),
        format!("theme=dark;{pair}"),
        format!("{pair} ; theme=dark"),
    ] {
        assert_eq!(
            status_of(&state, "/admin/api/me", &header_value).await,
            StatusCode::OK,
            "{header_value}"
        );
    }

    // HTTP/2 clients may send each cookie in its own `Cookie` header.
    let req = Request::builder()
        .uri("/admin/api/me")
        .header(header::COOKIE, "theme=dark")
        .header(header::COOKIE, &pair)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "a second Cookie header");

    // A cookie whose name merely contains the session cookie's name is not it.
    for header_value in [
        format!("xfp_session={token}"),
        format!("fp_session_old={token}"),
    ] {
        assert_eq!(
            status_of(&state, "/admin/api/me", &header_value).await,
            StatusCode::UNAUTHORIZED,
            "{header_value}"
        );
    }
}

// ---------------------------------------------------------------------------
// The cookie the server sets
// ---------------------------------------------------------------------------

#[tokio::test]
async fn login_sets_an_hour_long_admin_scoped_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", PASSWORD, "administrator").await;

    let (status, set_cookie, _) = do_login(&state, "jane", PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let set_cookie = set_cookie.expect("login sets a cookie");
    let pair = session_pair(&set_cookie);
    assert_eq!(
        set_cookie,
        format!("{pair}; HttpOnly; SameSite=Strict; Path=/admin; Max-Age=3600"),
        "TTL_MS is one hour, so Max-Age is 3600 seconds; no Secure on plain-HTTP dev"
    );
}

#[tokio::test]
async fn a_secure_deployment_marks_the_login_and_logout_cookies_secure() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let admin = AdminConfig {
        cookie_secure: true,
        ..state.admin.clone().expect("admin enabled")
    };
    let state = state.with_admin(admin);
    seed_user(&store, "jane", PASSWORD, "administrator").await;

    let (status, set_cookie, _) = do_login(&state, "jane", PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let set_cookie = set_cookie.expect("login sets a cookie");
    let pair = session_pair(&set_cookie);
    assert_eq!(
        set_cookie,
        format!("{pair}; HttpOnly; SameSite=Strict; Path=/admin; Max-Age=3600; Secure")
    );

    let (status, cleared) = logout(&state, &pair).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        cleared,
        "fp_session=; HttpOnly; SameSite=Strict; Path=/admin; Max-Age=0; Secure"
    );
}
