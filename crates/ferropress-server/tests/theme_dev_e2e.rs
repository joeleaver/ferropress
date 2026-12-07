//! Theme development mode, driven through the real `ferropress-server` binary: with
//! `FERROPRESS_THEME_DEV=1` and the default relative `./themes` dir, a template edit is
//! served with no restart, as soon as the server serves the live revision it becomes. The server runs inside a tempdir (a hidden `.tmp…`
//! folder), the case where a watcher that compared event paths against the relative dir saw
//! every change as hidden and never reloaded. `FERROPRESS_THEME_DEV=0` is accepted too (a plain
//! bool flag refused `1` and `0` alike, so the server did not start).

mod common;

use common::{Server, install_example_theme};

const USERNAME: &str = "owner";
const PASSWORD: &str = "theme-dev-e2e-password";
const ADMIN_ENV: [(&str, &str); 2] = [
    ("FERROPRESS_BOOTSTRAP_ADMIN_USER", USERNAME),
    ("FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD", PASSWORD),
];

/// Log in and make the example theme the active one.
fn activate_example_theme(server: &Server) {
    let cookie = server.login(USERNAME, PASSWORD).expect("log in");
    let status = server.send_json(
        "PUT",
        "/admin/api/settings",
        &cookie,
        &serde_json::json!({ "values": { "appearance.theme": "minimal" } }),
    );
    assert_eq!(status, 200, "switching to the example theme");
}

#[test]
fn theme_dev_from_the_environment_reloads_a_template_edit() {
    let work = tempfile::tempdir().expect("tempdir");
    let theme = install_example_theme(work.path());
    let mut env = ADMIN_ENV.to_vec();
    env.push(("FERROPRESS_THEME_DEV", "1"));
    let server = Server::start_logged(work.path(), &env);
    activate_example_theme(&server);
    let (status, html) = server.get("/", "");
    assert_eq!(status, 200);
    assert!(!html.contains("EDITED-ON-DISK"), "{html}");

    let home = theme.join("home.html");
    let source = std::fs::read_to_string(&home).expect("read home.html");
    let edited = source.replacen("{% block main %}", "{% block main %}EDITED-ON-DISK", 1);
    assert_ne!(
        edited, source,
        "the example's home.html fills the main block"
    );
    // Save it the way an editor does, to a hidden file renamed over it, so no reload sees
    // half a file.
    let temp = theme.join(".home.html.tmp");
    std::fs::write(&temp, edited).expect("write the edit");
    std::fs::rename(&temp, &home).expect("save home.html");

    // The edit reaches the page through a chain: the watcher reloads the folder, the base
    // check records it as a new base and publishes it as the theme's next live revision,
    // and the store's change feed brings that revision in. The server logs each live
    // revision it serves once requests see it; after each, the page is read again, until it
    // shows the edit.
    loop {
        server.wait_for_log("a new live revision of the example theme", |line| {
            line.contains("serving the theme's stored live revision")
                && line.contains("theme=minimal")
        });
        let (_, html) = server.get("/", "");
        if html.contains("EDITED-ON-DISK") {
            break;
        }
    }
}

#[test]
fn theme_dev_off_in_the_environment_still_starts() {
    let work = tempfile::tempdir().expect("tempdir");
    install_example_theme(work.path());
    let server = Server::start_with_env(work.path(), &[("FERROPRESS_THEME_DEV", "0")]);
    let (status, _) = server.get("/", "");
    assert_eq!(status, 200);
}
