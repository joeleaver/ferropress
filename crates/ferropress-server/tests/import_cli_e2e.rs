//! `import wordpress --as <user>`, driven through the real `ferropress-server` binary:
//! only an Administrator may import; an Editor or an Author is refused, saying so,
//! before anything is written.

mod common;

use std::path::Path;
use std::process::{Command, Output};

use common::{BIN, run_cli};

const PASSWORD: &str = "import-cli-e2e-password";
const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ferropress-import/tests/fixtures/sample.wxr"
);

fn create_user(work: &Path, username: &str, role: &str) {
    let status = run_cli(
        work,
        "create-user",
        &[
            "--username",
            username,
            "--password",
            PASSWORD,
            "--role",
            role,
        ],
    );
    assert!(status.success(), "create-user {username} failed: {status}");
}

/// A dry run of the sample export as `user` (a dry run fetches no media, so the test
/// needs no network).
fn import_as(work: &Path, user: &str) -> Output {
    Command::new(BIN)
        .current_dir(work)
        .args(["import", "wordpress", SAMPLE, "--dry-run", "--as", user])
        .arg("--data-dir")
        .arg(work.join("db"))
        .env_remove("FERROPRESS_STORE")
        .env_remove("FERROPRESS_DATA_DIR")
        .env_remove("FERROPRESS_BLOB_DIR")
        .output()
        .expect("run import wordpress")
}

#[test]
fn only_an_administrator_may_import_from_the_command_line() {
    let work = tempfile::tempdir().expect("tempdir");
    create_user(work.path(), "owner", "administrator");
    create_user(work.path(), "ed", "editor");
    create_user(work.path(), "writer", "author");

    for user in ["ed", "writer"] {
        let out = import_as(work.path(), user);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "--as {user} must be refused");
        assert!(
            stderr.contains("only Administrators can import a WordPress export"),
            "--as {user}: {stderr}"
        );
        assert!(
            out.stdout.is_empty(),
            "--as {user} reports nothing: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    let out = import_as(work.path(), "owner");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "--as owner: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("Dry run of"), "{stdout}");
}
