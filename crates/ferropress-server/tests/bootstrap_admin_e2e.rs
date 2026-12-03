//! The bootstrap admin, driven through the real `ferropress-server` binary with
//! nothing but `serve` and its environment (a hosted install has no shell for
//! `create-user`): the first start creates the administrator, who can log in;
//! a later start without the secrets keeps the account; and a half-set pair
//! fails startup. The provisioning rules themselves (no-op when users exist, a
//! changed password kept, racing starts) are unit-tested in the server's
//! `bootstrap` module and, on both store adapters, in
//! `ferropress-store-conformance`.

mod common;

use common::{Server, serve_fails};

const USER_KEY: &str = "FERROPRESS_BOOTSTRAP_ADMIN_USER";
const PASSWORD_KEY: &str = "FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD";
const USERNAME: &str = "owner";
const PASSWORD: &str = "bootstrap-e2e-password";

#[test]
fn serve_creates_the_first_admin_from_its_environment() {
    let work = tempfile::tempdir().expect("tempdir");

    // The embedded store belongs to one process at a time, so each server
    // stops (the guard drops) before the next starts.
    {
        let server = Server::start_with_env(
            work.path(),
            &[(USER_KEY, USERNAME), (PASSWORD_KEY, PASSWORD)],
        );
        let cookie = server.login(USERNAME, PASSWORD).expect("log in");
        let (status, me) = server.get("/admin/api/me", &cookie);
        assert_eq!(status, 200);
        let me: serde_json::Value = serde_json::from_str(&me).expect("me JSON");
        assert_eq!(me["user"]["username"], USERNAME);
        assert_eq!(me["user"]["role"], "administrator");
    }

    // The secrets removed after the first boot: the account stays.
    let server = Server::start(work.path());
    server.login(USERNAME, PASSWORD).expect("log in again");
}

#[test]
fn a_half_set_bootstrap_admin_fails_startup() {
    let work = tempfile::tempdir().expect("tempdir");
    let stderr = serve_fails(work.path(), &[(USER_KEY, USERNAME)]);
    assert!(stderr.contains(PASSWORD_KEY), "{stderr}");
}
