//! The fresh-install path, driven through the real `ferropress-server` binary:
//! `create-user` on an empty data dir, then `serve`, then the admin API. A fresh
//! install must have the default Categories and Tags taxonomies with no other
//! tool run (no `ferropress-schema migrate`), and a later start must not bring
//! back a default the owner deleted.
//!
//! This pins the composition root's boot sequence itself: drop the
//! provisioning call from `serve` and the first assertion fails. The seed's
//! semantics on both store adapters (idempotence, concurrent boots, re-keyed
//! defaults) are covered in `ferropress-store-conformance`.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ferropress_core::TAXONOMY_TYPE;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

const BIN: &str = env!("CARGO_BIN_EXE_ferropress-server");
const USERNAME: &str = "owner";
const PASSWORD: &str = "fresh-install-e2e-password";
/// How long a `serve` boot may take before the test fails.
const BOOT_TIMEOUT: Duration = Duration::from_secs(60);

/// A `serve` child process, killed when dropped so a failing assertion never
/// leaks a server.
struct Server {
    child: Child,
    addr: SocketAddr,
}

impl Server {
    /// Start `serve` on `data_dir` (embedded store) with the admin API enabled,
    /// and wait until it accepts connections.
    fn start(work: &Path) -> Self {
        let addr = free_addr();
        let mut child = Command::new(BIN)
            .current_dir(work)
            .args(["serve", "--data-dir"])
            .arg(work.join("db"))
            .arg("--blob-dir")
            .arg(work.join("blobs"))
            .args([
                "--bind",
                &addr.to_string(),
                "--admin-cookie-secure",
                "false",
            ])
            .env(
                "FERROPRESS_ADMIN_SECRET",
                "00112233445566778899aabbccddeeff",
            )
            .env_remove("FERROPRESS_STORE")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ferropress-server serve");
        let deadline = Instant::now() + BOOT_TIMEOUT;
        while TcpStream::connect(addr).is_err() {
            if let Some(status) = child.try_wait().expect("poll the server") {
                panic!("`serve` exited before listening: {status}");
            }
            assert!(
                Instant::now() < deadline,
                "`serve` did not listen within {BOOT_TIMEOUT:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        Self { child, addr }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// Log in as the created user; the session cookie to send back.
    fn login(&self) -> String {
        let body = serde_json::json!({ "username": USERNAME, "password": PASSWORD });
        let response = ureq::post(&self.url("/admin/api/login"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .expect("log in");
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .expect("login sets the session cookie")
            .to_str()
            .expect("an ASCII cookie");
        set_cookie
            .split(';')
            .next()
            .expect("a name=value pair")
            .to_owned()
    }

    /// The taxonomy keys the admin's Categories screen is built from, sorted.
    fn taxonomy_keys(&self) -> Vec<String> {
        let cookie = self.login();
        let text = ureq::get(&self.url("/admin/api/taxonomies"))
            .header("Cookie", &cookie)
            .call()
            .expect("list taxonomies")
            .body_mut()
            .read_to_string()
            .expect("read the taxonomy list");
        let list: Vec<serde_json::Value> = serde_json::from_str(&text).expect("taxonomy JSON");
        list.iter()
            .map(|t| t["key"].as_str().expect("a string key").to_owned())
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A loopback address with a port nothing is listening on right now.
fn free_addr() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("reserve a loopback port")
}

fn create_user(work: &Path) {
    let status = Command::new(BIN)
        .current_dir(work)
        .args(["create-user", "--data-dir"])
        .arg(work.join("db"))
        .args(["--username", USERNAME, "--password", PASSWORD])
        .env_remove("FERROPRESS_STORE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("run create-user");
    assert!(status.success(), "create-user failed: {status}");
}

/// Delete the taxonomy keyed `key` straight in the (stopped) server's store,
/// as the owner removing a default would.
async fn delete_taxonomy(data_dir: &Path, key: &str) {
    let store = EmbeddedStore::open(data_dir).expect("open the stopped server's store");
    let taxonomy = TypeName::from(TAXONOMY_TYPE);
    let row = store
        .scan(&taxonomy)
        .await
        .expect("scan taxonomies")
        .into_iter()
        .find(|row| row.get("key") == Some(&Value::String(key.to_owned())))
        .unwrap_or_else(|| panic!("no taxonomy keyed {key:?}"));
    store.delete(&taxonomy, row.id).await.expect("delete");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fresh_install_has_default_taxonomies_and_a_deleted_one_stays_gone() {
    let work = tempfile::tempdir().expect("tempdir");
    create_user(work.path());

    // First start on the fresh store: both defaults exist.
    let server = Server::start(work.path());
    assert_eq!(server.taxonomy_keys(), ["category", "tag"]);
    drop(server);

    // A restart neither duplicates them nor needs anything else.
    let server = Server::start(work.path());
    assert_eq!(server.taxonomy_keys(), ["category", "tag"]);
    drop(server);

    // The owner deletes Categories; the next start leaves it deleted.
    delete_taxonomy(&work.path().join("db"), "category").await;
    let server = Server::start(work.path());
    assert_eq!(server.taxonomy_keys(), ["tag"]);
}
