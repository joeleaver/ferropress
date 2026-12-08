//! A `ferropress-server` binary harness shared by the end-to-end tests: run the
//! one-shot subcommands, and start `serve` on an embedded store.
//!
//! Each e2e test binary compiles its own copy and uses only some helpers.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const BIN: &str = env!("CARGO_BIN_EXE_ferropress-server");
/// How long a `serve` boot may take before the test fails.
const BOOT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long [`Server::wait_for_log`] waits for a line before failing. Not a latency
/// expectation: the wait ends on the line itself, and this only fails a test whose server
/// never logs it, instead of hanging.
const LOG_HANG_GUARD: Duration = Duration::from_secs(120);

/// Run a one-shot subcommand (`create-user`, `set-password`, …) against the
/// embedded store under `work/db`; returns its exit status.
pub fn run_cli(work: &Path, subcommand: &str, args: &[&str]) -> ExitStatus {
    Command::new(BIN)
        .current_dir(work)
        .args([subcommand, "--data-dir"])
        .arg(work.join("db"))
        .args(args)
        .env_remove("FERROPRESS_STORE")
        .env_remove("FERROPRESS_THEMES_DIR")
        .env_remove("FERROPRESS_THEME_DEV")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap_or_else(|e| panic!("run {subcommand}: {e}"))
}

/// `create-user` with `username` + `password` (default role: administrator).
pub fn create_user(work: &Path, username: &str, password: &str) {
    let status = run_cli(
        work,
        "create-user",
        &["--username", username, "--password", password],
    );
    assert!(status.success(), "create-user failed: {status}");
}

/// The log line `serve` writes once it listens, with the address it bound (`addr=…`).
const LISTENING: &str = "ferropress-http listening";

/// A `serve` child process, killed when dropped so a failing assertion never
/// leaks a server.
///
/// The server binds port 0, so the system gives it a port no one else holds, and the
/// harness learns which from its [`LISTENING`] log line. Reserving a free port first and
/// passing it in would release it before the server binds it, and in that gap another
/// test's server can take it: this server then fails to bind, while the harness, connecting
/// to the port, talks to the other one until its test ends and drops it.
pub struct Server {
    child: Child,
    addr: SocketAddr,
    /// The server's log lines, as a thread reads them from its stdout.
    logs: mpsc::Receiver<String>,
    /// Lines read while waiting for [`LISTENING`], not yet seen by [`Server::wait_for_log`].
    early: RefCell<VecDeque<String>>,
}

impl Server {
    /// Start `serve` on `work/db` (embedded store) with the admin API enabled,
    /// and wait until it accepts connections.
    pub fn start(work: &Path) -> Self {
        Self::start_with_env(work, &[])
    }

    /// [`Self::start`], with `env` set on the server process as well.
    pub fn start_with_env(work: &Path, env: &[(&str, &str)]) -> Self {
        Self::start_logged(work, env)
    }

    /// [`Self::start_with_env`], logging at `info` (plain text, no colour), with its log
    /// lines kept for [`Self::wait_for_log`]. A thread reads them as they come, so the
    /// server never blocks on a full pipe. Every server is started this way: its
    /// [`LISTENING`] line says which port it bound.
    pub fn start_logged(work: &Path, env: &[(&str, &str)]) -> Self {
        let mut child = serve_command(work, any_port(), env)
            .env("RUST_LOG", "info")
            .env("NO_COLOR", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ferropress-server serve");
        let stdout = child.stdout.take().expect("the piped stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                // The test may have stopped listening; keep draining the pipe regardless.
                let _ = tx.send(strip_ansi(&line));
            }
        });
        Self::listening(child, rx)
    }

    /// Wait until `child` logs that it listens, and on which address; the lines before
    /// are kept for [`Self::wait_for_log`].
    fn listening(mut child: Child, logs: mpsc::Receiver<String>) -> Self {
        let deadline = Instant::now() + BOOT_TIMEOUT;
        let mut early = VecDeque::new();
        let addr = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match logs.recv_timeout(left) {
                Ok(line) => match listening_addr(&line) {
                    Some(addr) => break addr,
                    None => early.push_back(line),
                },
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("`serve` did not listen within {BOOT_TIMEOUT:?}")
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let status = child.wait().expect("wait for the server");
                    panic!("`serve` exited before listening: {status}");
                }
            }
        };
        Self {
            child,
            addr,
            logs,
            early: RefCell::new(early),
        }
    }

    /// Wait for the next log line (after those already read) that `matches`, and return it.
    /// Panics, naming `what`, if the server exits first or logs no such line within
    /// [`LOG_HANG_GUARD`].
    pub fn wait_for_log(&self, what: &str, matches: impl Fn(&str) -> bool) -> String {
        while let Some(line) = self.early.borrow_mut().pop_front() {
            if matches(&line) {
                return line;
            }
        }
        let logs = &self.logs;
        let deadline = Instant::now() + LOG_HANG_GUARD;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match logs.recv_timeout(left) {
                Ok(line) if matches(&line) => return line,
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    panic!("the server logged no line for {what} within {LOG_HANG_GUARD:?}")
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("the server exited before logging {what}")
                }
            }
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// An HTTP client that reports every status instead of failing on 4xx/5xx.
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into()
    }

    /// Log in; the session cookie (`name=value`) to send back, or the status of a
    /// refused login.
    pub fn login(&self, username: &str, password: &str) -> Result<String, u16> {
        let body = serde_json::json!({ "username": username, "password": password });
        let response = Self::agent()
            .post(&self.url("/admin/api/login"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .expect("send the login");
        if response.status() != 200 {
            return Err(response.status().as_u16());
        }
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .expect("login sets the session cookie")
            .to_str()
            .expect("an ASCII cookie");
        Ok(set_cookie
            .split(';')
            .next()
            .expect("a name=value pair")
            .to_owned())
    }

    /// GET `path` with the session `cookie`; the status and body.
    pub fn get(&self, path: &str, cookie: &str) -> (u16, String) {
        let mut response = Self::agent()
            .get(&self.url(path))
            .header("Cookie", cookie)
            .call()
            .unwrap_or_else(|e| panic!("GET {path}: {e}"));
        let body = response.body_mut().read_to_string().expect("read the body");
        (response.status().as_u16(), body)
    }

    /// Send `body` as JSON with `method` to `path` with the session `cookie`; the status.
    pub fn send_json(
        &self,
        method: &str,
        path: &str,
        cookie: &str,
        body: &serde_json::Value,
    ) -> u16 {
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(self.url(path))
            .header("Cookie", cookie)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .expect("a well-formed request");
        Self::agent()
            .run(request)
            .unwrap_or_else(|e| panic!("{method} {path}: {e}"))
            .status()
            .as_u16()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run `serve` with `env`, expecting it to fail before it listens; its stderr.
pub fn serve_fails(work: &Path, env: &[(&str, &str)]) -> String {
    let output = serve_command(work, any_port(), env)
        .output()
        .expect("run ferropress-server serve");
    assert!(
        !output.status.success(),
        "`serve` was expected to fail at startup"
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// `serve` on `work/db` (embedded store) at `addr`, admin API enabled, with
/// `env` set. The bootstrap-admin secrets are cleared first, so only `env`
/// can set them.
fn serve_command(work: &Path, addr: SocketAddr, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(BIN);
    command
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
        .env_remove("FERROPRESS_THEMES_DIR")
        .env_remove("FERROPRESS_THEME_DEV")
        .env_remove("FERROPRESS_BOOTSTRAP_ADMIN_USER")
        .env_remove("FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD")
        .envs(env.iter().copied());
    command
}

/// The loopback address with port 0: the server binds whatever port the system gives it
/// (see [`Server`]).
fn any_port() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

/// The address in `line` if it is the server's [`LISTENING`] line (`… addr=127.0.0.1:43211`).
fn listening_addr(line: &str) -> Option<SocketAddr> {
    if !line.contains(LISTENING) {
        return None;
    }
    let addr = line
        .split_whitespace()
        .find_map(|w| w.strip_prefix("addr="))?;
    Some(
        addr.parse()
            .unwrap_or_else(|e| panic!("the listening line's address {addr:?}: {e}")),
    )
}

/// Copy the bundled example theme into `<work>/themes/minimal` (the default themes dir,
/// relative to the server's working directory) and return the copy's path.
pub fn install_example_theme(work: &Path) -> std::path::PathBuf {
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

/// `line` without ANSI escape sequences (`ESC [ … letter`), in case colour is forced on.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // Skip the `[`, the parameters, and the final letter.
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}
