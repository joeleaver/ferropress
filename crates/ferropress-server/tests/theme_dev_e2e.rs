//! Theme development mode, driven through the real `ferropress-server` binary: with
//! `FERROPRESS_THEME_DEV=1` and the default relative `./themes` dir, a template edit shows on
//! the next request with no restart. The server runs inside a tempdir (a hidden `.tmp…`
//! folder), the case where a watcher that compared event paths against the relative dir saw
//! every change as hidden and never reloaded. `FERROPRESS_THEME_DEV=0` is accepted too (a plain
//! bool flag refused `1` and `0` alike, so the server did not start).

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::Server;

const USERNAME: &str = "owner";
const PASSWORD: &str = "theme-dev-e2e-password";
const ADMIN_ENV: [(&str, &str); 2] = [
    ("FERROPRESS_BOOTSTRAP_ADMIN_USER", USERNAME),
    ("FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD", PASSWORD),
];

/// Copy the bundled example theme into `<work>/themes/minimal` (the default themes dir, relative
/// to the server's working directory).
fn install_example_theme(work: &Path) -> std::path::PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
    let to = work.join("themes/minimal");
    copy_dir(&from, &to);
    to
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create the theme dir");
    for entry in std::fs::read_dir(from).expect("read the example theme") {
        let entry = entry.expect("a dir entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy a theme file");
        }
    }
}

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
    let server = Server::start_with_env(work.path(), &env);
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
    std::fs::write(&home, edited).expect("edit home.html");

    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        let (_, html) = server.get("/", "");
        if html.contains("EDITED-ON-DISK") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the edit was not served within 1.5s"
        );
        std::thread::sleep(Duration::from_millis(25));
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
