//! A real `rhypedb-server` child process for the remote half of the suite.
//!
//! Each [`RhypedbServer`] owns a temp dir holding Ferropress's canonical schema
//! file and the data dir, listens on ephemeral loopback ports, and is killed on
//! drop. [`kill`](RhypedbServer::kill) + [`start_again`](RhypedbServer::start_again)
//! restart it on the SAME ports and data dir, which is how the suite exercises
//! the remote change feed's reconnect.
//!
//! The binary is the one `xtask rhypedb-server` installs at the workspace's
//! pinned rhypedb rev (`target/rhypedb-server/bin/rhypedb-server`), or
//! `FERROPRESS_RHYPEDB_SERVER_BIN`. A missing binary panics with how to build
//! it: this module is only used when the remote half was asked for.

use std::fs::File;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use tempfile::TempDir;

use ferropress_store_remote::{RemoteOptions, RemoteStore};

/// Env var naming the server binary, overriding the xtask install location.
pub const SERVER_BIN_ENV: &str = "FERROPRESS_RHYPEDB_SERVER_BIN";

/// The repo root (this crate is `crates/ferropress-store-conformance`).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate sits two levels under the repo root")
        .to_path_buf()
}

/// The server binary to run, or a panic explaining how to get it.
fn server_bin() -> PathBuf {
    let bin = std::env::var_os(SERVER_BIN_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target/rhypedb-server/bin/rhypedb-server"));
    assert!(
        bin.is_file(),
        "the remote conformance suite needs rhypedb-server at {} — build it at the pinned rev \
         with `cargo run --manifest-path xtask/Cargo.toml -- rhypedb-server`, or set {SERVER_BIN_ENV}",
        bin.display()
    );
    bin
}

/// An unused loopback port. The listener is dropped before the server binds,
/// so another process could take the port in between; [`RhypedbServer::start`]
/// surfaces that as a failed start with the server's log.
fn free_port() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("reserve an ephemeral port")
}

/// A running (or killed, restartable) rhypedb-server child.
pub struct RhypedbServer {
    bin: PathBuf,
    dir: TempDir,
    tcp: SocketAddr,
    http: SocketAddr,
    child: Option<Child>,
    starts: u32,
}

impl RhypedbServer {
    /// Write the schema, pick ports, and start the server.
    pub fn start() -> Self {
        let dir = tempfile::tempdir().expect("server temp dir");
        std::fs::write(
            dir.path().join("schema.sdl"),
            ferropress_schema_sdl::schema_sdl(),
        )
        .expect("write the schema file");
        let mut server = Self {
            bin: server_bin(),
            dir,
            tcp: free_port(),
            http: free_port(),
            child: None,
            starts: 0,
        };
        server.start_again();
        server
    }

    /// The binary TCP address (`host:port`).
    pub fn tcp_addr(&self) -> String {
        self.tcp.to_string()
    }

    /// The HTTP base URL.
    pub fn http_base(&self) -> String {
        format!("http://{}", self.http)
    }

    /// Connect a [`RemoteStore`] to this server with `opts`. The store's own
    /// bounded connect retry covers the server's startup.
    pub async fn connect_with(&self, opts: RemoteOptions) -> RemoteStore {
        match RemoteStore::connect(&self.tcp_addr(), &self.http_base(), opts).await {
            Ok(store) => store,
            Err(e) => panic!(
                "connecting to the test server failed: {e}\n{}",
                self.log_tail()
            ),
        }
    }

    /// Connect with the default options.
    pub async fn connect(&self) -> RemoteStore {
        self.connect_with(RemoteOptions::default()).await
    }

    /// Kill the server process (SIGKILL) and reap it. Its data dir and ports
    /// are kept for [`start_again`](Self::start_again).
    pub fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Already exited is fine: the goal is "not running".
            let _ = child.kill();
            child.wait().expect("reap the killed server");
        }
    }

    /// Replace the schema file the next [`start_again`](Self::start_again)
    /// serves (to restart the server with another schema).
    pub fn write_schema(&self, sdl: &str) {
        std::fs::write(self.dir.path().join("schema.sdl"), sdl).expect("write the schema file");
    }

    /// (Re)start the server on the same ports and data dir.
    pub fn start_again(&mut self) {
        assert!(self.child.is_none(), "the server is already running");
        self.starts += 1;
        let log = File::create(self.log_path()).expect("server log file");
        let err = log.try_clone().expect("clone the log handle");
        let child = Command::new(&self.bin)
            .arg("--schema")
            .arg(self.dir.path().join("schema.sdl"))
            .arg("--data-dir")
            .arg(self.dir.path().join("data"))
            .arg("--listen")
            .arg(self.http.to_string())
            .arg("--tcp-listen")
            .arg(self.tcp.to_string())
            // The embedding model is fetched once into a cache CI keeps.
            .env("FASTEMBED_CACHE_PATH", fastembed_cache())
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(err)
            .spawn()
            .unwrap_or_else(|e| panic!("spawning {}: {e}", self.bin.display()));
        self.child = Some(child);
    }

    fn log_path(&self) -> PathBuf {
        self.dir.path().join(format!("server-{}.log", self.starts))
    }

    /// The end of the current run's server log, for failure messages.
    pub fn log_tail(&self) -> String {
        let text = std::fs::read_to_string(self.log_path()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let tail = lines[lines.len().saturating_sub(40)..].join("\n");
        format!("--- rhypedb-server log (last 40 lines) ---\n{tail}")
    }
}

impl Drop for RhypedbServer {
    fn drop(&mut self) {
        self.kill();
    }
}

/// `FASTEMBED_CACHE_PATH` for the child: the caller's, else
/// `target/fastembed-cache` under the repo root.
fn fastembed_cache() -> PathBuf {
    std::env::var_os("FASTEMBED_CACHE_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target/fastembed-cache"))
}
