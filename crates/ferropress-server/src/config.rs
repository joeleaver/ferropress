//! Server configuration — the knobs the composition root reads to SELECT and
//! parameterize adapters. Parsed from CLI flags + environment (clap `env`), so a
//! self-host deployment can configure purely through env vars.
//!
//! This is the only place that names deployment-shaped concepts (data dir, bind
//! address, ACME mode); the ports themselves stay engine-shaped.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// How TLS is handled. Mirrors the two `ferropress-cert-acme` modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TlsMode {
    /// Serve plain HTTP behind a TLS-terminating reverse proxy (default).
    Proxy,
    /// Terminate TLS in-process via embedded ACME (rustls-acme).
    Acme,
}

/// Which rhypedb adapter backs the content store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum StoreBackend {
    /// The in-process engine over a local data dir (the default).
    Embedded,
    /// A `rhypedb-server` reached over the network. Chosen only explicitly,
    /// never as a fallback; needs `--rhypedb-addr` and `--rhypedb-http`.
    Remote,
}

/// Store selection, shared by every subcommand that opens the store.
#[derive(Debug, Clone, Args)]
pub struct StoreArgs {
    /// Store backend: `embedded` (default) or `remote`.
    #[arg(long = "store", env = "FERROPRESS_STORE", value_enum, default_value_t = StoreBackend::Embedded)]
    pub backend: StoreBackend,

    /// Directory holding the embedded rhypedb database (embedded backend; must
    /// match across the server and the admin subcommands).
    #[arg(long, env = "FERROPRESS_DATA_DIR", default_value = "./data/db")]
    pub data_dir: PathBuf,

    /// The rhypedb server's binary TCP address, `host:port` (remote backend
    /// only; required there). The env name is the one jkbase injects into the
    /// apps it hosts, so it may be set while the backend is embedded: it is
    /// then unused (and logged as such), never a reason to switch backends.
    #[arg(long, env = "JKBASE_DB_TCP_ADDR")]
    pub rhypedb_addr: Option<String>,

    /// The rhypedb server's HTTP base URL, e.g. `http://db.internal:7000`, used
    /// to verify its schema at connect and after every reconnect (remote
    /// backend only; required there). It must reach the SAME server process as
    /// `--rhypedb-addr`: the binary protocol cannot identify its server, so the
    /// check trusts that pairing. Injected by jkbase like `JKBASE_DB_TCP_ADDR`,
    /// and likewise unused unless the backend is explicitly `remote`.
    #[arg(long, env = "JKBASE_DB_HTTP_URL")]
    pub rhypedb_http: Option<String>,

    /// Seconds between the remote change feed's canary rounds (remote backend
    /// only): each writes a heartbeat that must come back on the feed's own
    /// subscription, proving it still delivers. Keep it below the idle timeout
    /// of every NAT or load balancer between this server and rhypedb (an AWS
    /// NLB drops idle flows after 350s, HAProxy setups often after 50s); the
    /// heartbeat is what keeps the subscription's flow from idling.
    #[arg(
        long,
        env = "FERROPRESS_RHYPEDB_FEED_CANARY_SECS",
        default_value_t = 30
    )]
    pub rhypedb_feed_canary_secs: u64,

    /// Seconds a canary heartbeat may take to come back on the change feed's
    /// subscription (remote backend only). Past it the subscription is taken
    /// as cut off: the feed resubscribes and tells its consumers to resync.
    /// Raise it if heavy write bursts delay events on the server long enough
    /// to cause needless resyncs.
    #[arg(
        long,
        env = "FERROPRESS_RHYPEDB_FEED_CANARY_TIMEOUT_SECS",
        default_value_t = 10
    )]
    pub rhypedb_feed_canary_timeout_secs: u64,
}

/// A validated store choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreSelection {
    /// Open the embedded engine at this data dir.
    Embedded { data_dir: PathBuf },
    /// Connect to the rhypedb server at `addr` (TCP) / `http` (HTTP base),
    /// running each change feed's canary every `canary_interval` and allowing
    /// each heartbeat `canary_timeout` to arrive.
    Remote {
        addr: String,
        http: String,
        canary_interval: Duration,
        canary_timeout: Duration,
    },
}

impl StoreArgs {
    /// Validate the combination. The remote backend is chosen only by
    /// `--store remote` (FERROPRESS_STORE=remote) and then needs both
    /// addresses. With the embedded backend the addresses are ignored: jkbase
    /// injects them into every app it hosts, so their presence alone must not
    /// change (or fail) the store choice. See [`Self::unused_remote_addresses`].
    pub fn selection(&self) -> Result<StoreSelection, String> {
        match self.backend {
            StoreBackend::Embedded => Ok(StoreSelection::Embedded {
                data_dir: self.data_dir.clone(),
            }),
            StoreBackend::Remote => {
                let need = |v: &Option<String>, flag: &str, env: &str| {
                    v.clone()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| format!("`--store remote` needs {flag} ({env})"))
                };
                let at_least_one = |secs: u64, flag: &str, env: &str| {
                    if secs == 0 {
                        Err(format!("{flag} ({env}) must be at least 1"))
                    } else {
                        Ok(Duration::from_secs(secs))
                    }
                };
                let canary_interval = at_least_one(
                    self.rhypedb_feed_canary_secs,
                    "--rhypedb-feed-canary-secs",
                    "FERROPRESS_RHYPEDB_FEED_CANARY_SECS",
                )?;
                let canary_timeout = at_least_one(
                    self.rhypedb_feed_canary_timeout_secs,
                    "--rhypedb-feed-canary-timeout-secs",
                    "FERROPRESS_RHYPEDB_FEED_CANARY_TIMEOUT_SECS",
                )?;
                Ok(StoreSelection::Remote {
                    addr: need(&self.rhypedb_addr, "--rhypedb-addr", "JKBASE_DB_TCP_ADDR")?,
                    http: need(&self.rhypedb_http, "--rhypedb-http", "JKBASE_DB_HTTP_URL")?,
                    canary_interval,
                    canary_timeout,
                })
            }
        }
    }

    /// The remote addresses that are set but unused because the backend is
    /// embedded (so the caller can say so instead of ignoring them silently).
    pub fn unused_remote_addresses(&self) -> Vec<&'static str> {
        if self.backend == StoreBackend::Remote {
            return Vec::new();
        }
        [
            ("--rhypedb-addr (JKBASE_DB_TCP_ADDR)", &self.rhypedb_addr),
            ("--rhypedb-http (JKBASE_DB_HTTP_URL)", &self.rhypedb_http),
        ]
        .into_iter()
        .filter_map(|(name, v)| v.as_ref().map(|_| name))
        .collect()
    }
}

/// The secrets `serve` reads from the environment (or `--env-file`), which have
/// no flag: shown after the options in `serve --help`.
const SERVE_SECRETS_HELP: &str = "\
Secrets (environment or --env-file only; no flags):
  FERROPRESS_ADMIN_SECRET
          Signs admin sessions. Unset: the admin API and /admin are disabled.
  FERROPRESS_BOOTSTRAP_ADMIN_USER, FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD
          Create the first administrator at startup, with the same rules and
          password hashing as `create-user`: the way to get the first account
          on a hosted install with no shell. Only a store with NO users gets
          it; an existing user is never changed, so a password changed later
          is kept. Set both or neither: one alone, or a password under 8
          characters, fails startup. Safe to leave set, and can be removed
          after the first boot. If every user is deleted later, the next start
          with these set creates the first administrator again (any username).
          A start that stopped part-way through creating the account leaves
          it claimed for its username, and a start configured with another
          username then fails, naming the claimed one. To recover, either
          start with the claimed username (it finishes the job), or create any
          user with `create-user` (the next start sees users and drops the
          claim).";

/// Top-level CLI: the `serve`, `post`, `create-user` and `set-password` subcommands.
///
/// `--version` prints the crate version (the release version: a release tag must
/// equal it, see `docs/releases.md`).
#[derive(Debug, Parser)]
#[command(
    name = "ferropress-server",
    about = "Ferropress server + admin",
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// CLI subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the owned HTTP server.
    #[command(after_help = SERVE_SECRETS_HELP)]
    Serve(ServerConfig),
    /// Create a published post, then exit (admin / seeding).
    Post(PostArgs),
    /// Create an admin user (username + password + role), then exit. Seeds the
    /// first account so someone can sign in to the admin. (With no shell, as on a
    /// hosted install, `serve` creates the first one from the
    /// FERROPRESS_BOOTSTRAP_ADMIN_* secrets instead: see `serve --help`.)
    CreateUser(CreateUserArgs),
    /// Set an existing user's password, then exit. Also signs that user out
    /// everywhere: every admin session issued before the change stops working.
    SetPassword(SetPasswordArgs),
    /// Mint an API token for a user, print it once, then exit. A token is a bearer
    /// credential for MCP clients (`Authorization: Bearer fpat_…` on `/mcp`) that
    /// acts as the user, with the user's role. Users can also mint their own in the
    /// admin, under Profile → Your API tokens.
    CreateToken(CreateTokenArgs),
    /// List a user's API tokens (name, hint, created, last used), then exit.
    ListTokens(UserTokensArgs),
    /// Revoke one of a user's API tokens by id, then exit.
    RevokeToken(RevokeTokenArgs),
    /// Read the stored themes (status, history) and export a theme's live changes as a
    /// patch or into a folder, then exit. Never edits or reverts a theme: the admin and MCP
    /// do that.
    Theme(crate::theme_cli::ThemeArgs),
    /// Import another system's content (a WordPress export), then exit. Safe to run
    /// again: a re-run writes only what changed.
    Import(crate::import_cli::ImportArgs),
}

/// Arguments for `create-user`: seed a user with a password + role.
#[derive(Debug, Args)]
pub struct CreateUserArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Login username (the unique `slug`).
    #[arg(long)]
    pub username: String,

    /// Password (hashed with Argon2 before storage; never persisted in plaintext).
    #[arg(long)]
    pub password: String,

    /// Role: subscriber | contributor | author | editor | administrator.
    #[arg(long, default_value = "administrator")]
    pub role: String,

    /// Display name (defaults to the username).
    #[arg(long)]
    pub display_name: Option<String>,

    /// Email (defaults to `<username>@localhost`).
    #[arg(long)]
    pub email: Option<String>,
}

/// Arguments for `set-password`: replace a user's password (and revoke their
/// sessions).
#[derive(Debug, Args)]
pub struct SetPasswordArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Login username (the unique `slug`) of the existing user.
    #[arg(long)]
    pub username: String,

    /// The new password (hashed with Argon2 before storage; never persisted in
    /// plaintext).
    #[arg(long)]
    pub password: String,
}

/// Arguments for `create-token`.
#[derive(Debug, Args)]
pub struct CreateTokenArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Login username (the unique `slug`) of the user the token acts as.
    #[arg(long)]
    pub username: String,

    /// A name to tell the token apart in lists, e.g. "laptop agent".
    #[arg(long)]
    pub name: String,
}

/// Arguments for `list-tokens`.
#[derive(Debug, Args)]
pub struct UserTokensArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Login username (the unique `slug`) of the token owner.
    #[arg(long)]
    pub username: String,
}

/// Arguments for `revoke-token`.
#[derive(Debug, Args)]
pub struct RevokeTokenArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Login username (the unique `slug`) of the token owner.
    #[arg(long)]
    pub username: String,

    /// The token's id, as `list-tokens` prints it.
    #[arg(long)]
    pub id: u64,
}

/// Arguments for `post`: create a published post from the command line.
#[derive(Debug, Args)]
pub struct PostArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// URL slug — the post is served at `/<slug>`.
    #[arg(long)]
    pub slug: String,

    /// Post title (the page `<title>`).
    #[arg(long)]
    pub title: String,

    /// Body text, wrapped as a single paragraph block.
    #[arg(long)]
    pub body: String,
}

/// Server (serve) configuration — the knobs the composition root reads to SELECT
/// and parameterize adapters.
#[derive(Debug, Clone, Args)]
pub struct ServerConfig {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Directory holding blobs: media originals + prerendered HTML output.
    #[arg(long, env = "FERROPRESS_BLOB_DIR", default_value = "./data/blobs")]
    pub blob_dir: PathBuf,

    /// Address the HTTP server binds.
    #[arg(long, env = "FERROPRESS_BIND", default_value = "127.0.0.1:8080")]
    pub bind: SocketAddr,

    /// Optional dotenv file to seed the `SecretStore` before reading env.
    #[arg(long, env = "FERROPRESS_ENV_FILE")]
    pub env_file: Option<PathBuf>,

    /// TLS handling mode.
    #[arg(long, env = "FERROPRESS_TLS", value_enum, default_value_t = TlsMode::Proxy)]
    pub tls: TlsMode,

    /// ACME contact (e.g. `mailto:ops@example.com`), required when `--tls acme`.
    #[arg(long, env = "FERROPRESS_ACME_CONTACT")]
    pub acme_contact: Vec<String>,

    /// Public domain(s) for ACME issuance, required when `--tls acme`.
    #[arg(long, env = "FERROPRESS_ACME_DOMAIN")]
    pub acme_domain: Vec<String>,

    /// Cache directory for issued ACME certs + account key.
    #[arg(long, env = "FERROPRESS_ACME_CACHE", default_value = "./data/acme")]
    pub acme_cache: PathBuf,

    /// Directory holding the built wasm island bundle (the `dist/` output of
    /// `cargo xtask build-islands`). Served at `/_fp/islands`.
    #[arg(
        long,
        env = "FERROPRESS_ISLANDS_DIR",
        default_value = "./crates/ferropress-islands/dist"
    )]
    pub islands_dir: PathBuf,

    /// Directory of installed plugins — one subdirectory per plugin, each with a
    /// `plugin.toml` + its wasm (the `dist/` output of `cargo xtask build-plugins`).
    /// A missing directory just means no plugins are loaded.
    #[arg(long, env = "FERROPRESS_PLUGINS_DIR", default_value = "./plugins/dist")]
    pub plugins_dir: PathBuf,

    /// Directory of installed public themes — one subdirectory per theme, each with a
    /// `theme.toml` manifest (`id` + optional `name`), the four canonical templates
    /// `base.html` / `single.html` / `home.html` / `page-wide.html`, and a `page-<name>.html`
    /// for each page template the manifest declares. Discovered at boot on
    /// top of the always-present built-in default theme; a missing directory just means only
    /// the built-in theme is available. (Themes are plain files — no build step.) See
    /// `docs/themes.md`.
    #[arg(long, env = "FERROPRESS_THEMES_DIR", default_value = "./themes")]
    pub themes_dir: PathBuf,

    /// When this deployment's theme files were built (RFC 3339, for example
    /// `2026-12-04T15:00:00Z`; usually the image's build time). Optional. When this server and
    /// the one that recorded a theme's newest files both pass it, the stamps decide which
    /// files are newer, so an image built earlier never replaces newer files even if it boots
    /// later, and a revert in git ships without waiting for a person. Without it, files are
    /// ordered by when they first booted. See `docs/design/theme-editing.md`, section 3.3.
    #[arg(long, env = "FERROPRESS_THEMES_BUILT_AT", value_parser = parse_built_at)]
    pub themes_built_at: Option<i64>,

    /// Theme development mode: watch the themes directory and reload a theme as soon as one of
    /// its templates, its manifest or an asset changes, with no restart. An edit that no longer
    /// loads is logged and the theme's last good version keeps serving. Off by default, so a
    /// production site's themes never change underneath it. The environment variable takes
    /// the usual on/off spellings (`1`/`0`, `true`/`false`, `yes`/`no`, `on`/`off`).
    #[arg(
        long,
        env = "FERROPRESS_THEME_DEV",
        action = clap::ArgAction::SetTrue,
        value_parser = clap::builder::BoolishValueParser::new()
    )]
    pub theme_dev: bool,

    /// Directory holding the built wasm admin bundle (the `dist/` output of
    /// `cargo xtask build-admin`). Served at `/_fp/admin`; the SPA shell is at
    /// `/admin`. The admin API is enabled only when a signing secret is set (see
    /// `FERROPRESS_ADMIN_SECRET`), independent of whether this bundle exists.
    #[arg(
        long,
        env = "FERROPRESS_ADMIN_DIR",
        default_value = "./crates/ferropress-admin/dist"
    )]
    pub admin_dir: PathBuf,

    /// Mark the admin session cookie `Secure` (HTTPS-only). Default true; set false
    /// for local plain-HTTP development so the browser will store the cookie.
    #[arg(
        long,
        env = "FERROPRESS_ADMIN_COOKIE_SECURE",
        default_value_t = true,
        action = clap::ArgAction::Set
    )]
    pub admin_cookie_secure: bool,

    /// Admin session lifetime, in hours (cookie Max-Age + token expiry).
    #[arg(long, env = "FERROPRESS_ADMIN_SESSION_HOURS", default_value_t = 168)]
    pub admin_session_hours: u32,

    /// Let form webhooks reach loopback, private, shared (CGNAT) and unique-local
    /// addresses. Link-local and cloud metadata addresses stay blocked.
    #[arg(
        long,
        env = "FERROPRESS_FORM_WEBHOOK_ALLOW_PRIVATE",
        default_value_t = false,
        action = clap::ArgAction::Set
    )]
    pub form_webhook_allow_private: bool,

    /// A host form webhooks may use plain `http` for (repeat, or comma-separate in the
    /// env). Every other webhook must be `https`.
    #[arg(
        long,
        env = "FERROPRESS_FORM_WEBHOOK_HTTP_HOSTS",
        value_delimiter = ','
    )]
    pub form_webhook_http_host: Vec<String>,

    /// A proxy in front of this server, as an address or a CIDR block (repeat, or
    /// comma-separate in the env). Its `X-Forwarded-For` then names the client, which form
    /// rate limits count by, and its `X-Forwarded-Host` the site's host. From anyone else
    /// both are ignored.
    #[arg(long, env = "FERROPRESS_TRUSTED_PROXIES", value_delimiter = ',')]
    pub trusted_proxy: Vec<ferropress_http::TrustedProxy>,
}

/// Parse `--themes-built-at` (RFC 3339) into epoch milliseconds, UTC.
fn parse_built_at(text: &str) -> Result<i64, String> {
    let at = time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .map_err(|e| format!("not an RFC 3339 time (like 2026-12-04T15:00:00Z): {e}"))?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000)
        .map_err(|_| "the time is out of range".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_args(args: &[&str]) -> StoreArgs {
        let mut argv = vec![
            "ferropress-server",
            "post",
            "--slug",
            "s",
            "--title",
            "t",
            "--body",
            "b",
        ];
        argv.extend_from_slice(args);
        match Cli::try_parse_from(argv).expect("parses").command {
            Command::Post(p) => p.store,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn version_flag_prints_the_crate_version() {
        let err = Cli::try_parse_from(["ferropress-server", "--version"])
            .expect_err("--version exits through clap's display path");
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayVersion);
        assert_eq!(
            err.to_string(),
            format!("ferropress-server {}\n", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn embedded_is_the_default() {
        assert_eq!(
            store_args(&["--data-dir", "/d"]).selection(),
            Ok(StoreSelection::Embedded {
                data_dir: PathBuf::from("/d")
            })
        );
    }

    #[test]
    fn remote_needs_both_addresses() {
        let err = store_args(&["--store", "remote", "--rhypedb-addr", "db:7001"])
            .selection()
            .expect_err("http missing");
        assert!(err.contains("--rhypedb-http"), "{err}");
        let err = store_args(&["--store", "remote", "--rhypedb-http", "http://db:7000"])
            .selection()
            .expect_err("addr missing");
        assert!(err.contains("--rhypedb-addr"), "{err}");
        assert_eq!(
            store_args(&[
                "--store",
                "remote",
                "--rhypedb-addr",
                "db:7001",
                "--rhypedb-http",
                "http://db:7000"
            ])
            .selection(),
            Ok(StoreSelection::Remote {
                addr: "db:7001".to_owned(),
                http: "http://db:7000".to_owned(),
                canary_interval: Duration::from_secs(30),
                canary_timeout: Duration::from_secs(10),
            })
        );
    }

    /// The remote selection with one extra flag and its value.
    fn remote_with(flag: &str, value: &str) -> Result<StoreSelection, String> {
        store_args(&[
            "--store",
            "remote",
            "--rhypedb-addr",
            "db:7001",
            "--rhypedb-http",
            "http://db:7000",
            flag,
            value,
        ])
        .selection()
    }

    #[test]
    fn the_feed_canary_interval_is_configurable_and_never_zero() {
        let flag = "--rhypedb-feed-canary-secs";
        assert!(matches!(
            remote_with(flag, "45"),
            Ok(StoreSelection::Remote { canary_interval, .. })
                if canary_interval == Duration::from_secs(45)
        ));
        let err = remote_with(flag, "0").expect_err("a zero interval is refused");
        assert!(err.contains(flag), "{err}");
    }

    #[test]
    fn the_feed_canary_timeout_is_configurable_and_never_zero() {
        let flag = "--rhypedb-feed-canary-timeout-secs";
        assert!(matches!(
            remote_with(flag, "25"),
            Ok(StoreSelection::Remote { canary_timeout, .. })
                if canary_timeout == Duration::from_secs(25)
        ));
        let err = remote_with(flag, "0").expect_err("a zero timeout is refused");
        assert!(err.contains(flag), "{err}");
    }

    #[test]
    fn addresses_alone_never_switch_the_backend() {
        let args = store_args(&[
            "--data-dir",
            "/d",
            "--rhypedb-addr",
            "127.0.0.1:4201",
            "--rhypedb-http",
            "http://127.0.0.1:4200",
        ]);
        assert_eq!(
            args.selection(),
            Ok(StoreSelection::Embedded {
                data_dir: PathBuf::from("/d")
            })
        );
        assert_eq!(args.unused_remote_addresses().len(), 2);
        assert!(store_args(&[]).unused_remote_addresses().is_empty());
    }

    #[test]
    fn the_jkbase_injected_env_names_are_the_address_env() {
        let names = |id: &str| {
            use clap::CommandFactory;
            let cmd = Cli::command();
            let post = cmd.find_subcommand("post").expect("post").clone();
            post.get_arguments()
                .find(|a| a.get_id() == id)
                .and_then(|a| a.get_env())
                .map(|e| e.to_string_lossy().into_owned())
        };
        assert_eq!(names("rhypedb_addr").as_deref(), Some("JKBASE_DB_TCP_ADDR"));
        assert_eq!(names("rhypedb_http").as_deref(), Some("JKBASE_DB_HTTP_URL"));
    }

    /// Theme development mode is opt-in: a plain `serve` never watches the themes dir.
    #[test]
    fn theme_dev_is_off_unless_asked_for() {
        let theme_dev = |args: &[&str]| {
            let mut argv = vec!["ferropress-server", "serve"];
            argv.extend_from_slice(args);
            match Cli::try_parse_from(argv).expect("parses").command {
                Command::Serve(cfg) => cfg.theme_dev,
                other => panic!("unexpected {other:?}"),
            }
        };
        assert!(!theme_dev(&[]));
        assert!(theme_dev(&["--theme-dev"]));
        // `FERROPRESS_THEME_DEV=1`/`=0` is covered end to end in `tests/theme_dev_e2e.rs`
        // (the env var is set on a child process there, not raced in this one).
    }

    /// The build stamp parses as RFC 3339 into epoch milliseconds, and is absent unless given.
    #[test]
    fn themes_built_at_is_rfc_3339_in_milliseconds() {
        let built_at = |args: &[&str]| {
            let mut argv = vec!["ferropress-server", "serve"];
            argv.extend_from_slice(args);
            Cli::try_parse_from(argv).map(|cli| match cli.command {
                Command::Serve(cfg) => cfg.themes_built_at,
                other => panic!("unexpected {other:?}"),
            })
        };
        assert_eq!(built_at(&[]).unwrap(), None);
        assert_eq!(
            built_at(&["--themes-built-at", "2026-12-04T15:00:00.25Z"]).unwrap(),
            Some(1_796_396_400_250)
        );
        assert_eq!(
            built_at(&["--themes-built-at", "2026-12-04T16:00:00+01:00"]).unwrap(),
            Some(1_796_396_400_000)
        );
        assert!(built_at(&["--themes-built-at", "yesterday"]).is_err());
    }

    /// A trusted proxy is an address or a block, and anything else stops the server: a
    /// typo must not leave every visitor behind the proxy sharing one form rate limit.
    #[test]
    fn trusted_proxies_are_parsed_at_start() {
        let trusted = |args: &[&str]| {
            let mut argv = vec!["ferropress-server", "serve"];
            argv.extend_from_slice(args);
            Cli::try_parse_from(argv).map(|cli| match cli.command {
                Command::Serve(cfg) => cfg.trusted_proxy.len(),
                other => panic!("unexpected {other:?}"),
            })
        };
        assert_eq!(trusted(&[]).unwrap(), 0);
        let list = [
            "--trusted-proxy",
            "10.0.0.0/8,::1",
            "--trusted-proxy",
            "127.0.0.1",
        ];
        assert_eq!(trusted(&list).unwrap(), 3);
        assert!(trusted(&["--trusted-proxy", "proxy.local"]).is_err());
    }
}
