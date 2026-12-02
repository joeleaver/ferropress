//! `set-password`, driven through the real `ferropress-server` binary: it changes
//! the password AND revokes every session cookie issued before the change, so a
//! cookie from before (stolen, or on a lost device) stops working.

mod common;

use common::{Server, create_user, run_cli};

const USERNAME: &str = "owner";
const OLD_PASSWORD: &str = "set-password-e2e-old";
const NEW_PASSWORD: &str = "set-password-e2e-new";

#[test]
fn set_password_changes_the_password_and_revokes_old_sessions() {
    let work = tempfile::tempdir().expect("tempdir");
    create_user(work.path(), USERNAME, OLD_PASSWORD);

    // The embedded store belongs to one process at a time, so `serve` stops (the
    // guard drops) before the CLI opens the store.
    let old_cookie = {
        let server = Server::start(work.path());
        let cookie = server.login(USERNAME, OLD_PASSWORD).expect("log in");
        assert_eq!(server.get("/admin/api/me", &cookie).0, 200);
        cookie
    };

    let status = run_cli(
        work.path(),
        "set-password",
        &["--username", USERNAME, "--password", NEW_PASSWORD],
    );
    assert!(status.success(), "set-password failed: {status}");

    let server = Server::start(work.path());
    assert_eq!(
        server.get("/admin/api/me", &old_cookie).0,
        401,
        "a cookie from before the password change must be revoked"
    );
    assert_eq!(server.login(USERNAME, OLD_PASSWORD), Err(401));
    let cookie = server.login(USERNAME, NEW_PASSWORD).expect("log in");
    let (status, me) = server.get("/admin/api/me", &cookie);
    assert_eq!(status, 200);
    let me: serde_json::Value = serde_json::from_str(&me).expect("me JSON");
    assert_eq!(me["user"]["username"], USERNAME);
}

#[test]
fn set_password_for_an_unknown_user_fails() {
    let work = tempfile::tempdir().expect("tempdir");
    create_user(work.path(), USERNAME, OLD_PASSWORD);
    let status = run_cli(
        work.path(),
        "set-password",
        &["--username", "nobody", "--password", NEW_PASSWORD],
    );
    assert!(
        !status.success(),
        "set-password must fail for an unknown user"
    );
}
