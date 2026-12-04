//! Theme options, driven through the real `ferropress-server` binary: an admin writes one of
//! the active theme's declared options through the API, and the next page shows the new
//! value with no restart (the regen loop reloads the values and rebuilds the theme engine);
//! resetting it brings the default back the same way.

mod common;

use std::time::{Duration, Instant};

use common::{Server, install_example_theme};

const USERNAME: &str = "owner";
const PASSWORD: &str = "theme-settings-e2e-password";

#[test]
fn an_option_written_through_the_api_shows_on_the_next_page() {
    let work = tempfile::tempdir().expect("tempdir");
    let theme = install_example_theme(work.path());
    // Make the option visible on the home page (the example only uses it to pick full posts,
    // which needs posts to show).
    let home = theme.join("home.html");
    let source = std::fs::read_to_string(&home).expect("read home.html");
    let marked = source.replacen(
        "{% block main %}",
        "{% block main %}OPTION=[{{ theme_settings.home_full_posts }}]",
        1,
    );
    assert_ne!(
        marked, source,
        "the example's home.html fills the main block"
    );
    std::fs::write(&home, marked).expect("mark home.html");

    let server = Server::start_with_env(
        work.path(),
        &[
            ("FERROPRESS_BOOTSTRAP_ADMIN_USER", USERNAME),
            ("FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD", PASSWORD),
        ],
    );
    let cookie = server.login(USERNAME, PASSWORD).expect("log in");
    let status = server.send_json(
        "PUT",
        "/admin/api/settings",
        &cookie,
        &serde_json::json!({ "values": { "appearance.theme": "minimal" } }),
    );
    assert_eq!(status, 200, "switching to the example theme");
    wait_for(&server, "OPTION=[2]"); // the declared default

    let status = server.send_json(
        "PUT",
        "/admin/api/appearance/settings",
        &cookie,
        &serde_json::json!({ "values": { "home_full_posts": 5 } }),
    );
    assert_eq!(status, 200, "writing the option");
    wait_for(&server, "OPTION=[5]");

    // Resetting deletes the saved value (a `Setting` delete, not a write): the change feed
    // carries it too, and the default shows again.
    let status = server.send_json(
        "PUT",
        "/admin/api/appearance/settings",
        &cookie,
        &serde_json::json!({ "reset": ["home_full_posts"] }),
    );
    assert_eq!(status, 200, "resetting the option");
    wait_for(&server, "OPTION=[2]");
}

/// Poll the home page until it contains `needle` (the change feed applies asynchronously).
fn wait_for(server: &Server, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (status, html) = server.get("/", "");
        if status == 200 && html.contains(needle) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the home page never showed {needle:?}: {html}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
