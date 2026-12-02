//! # ferropress-store-remote
//!
//! The networked rhypedb adapter: implements the `RhypeStore` port (and the
//! plugin host's sync `ContentReader` / `ContentWriter` / `PluginSettingsReader`
//! ports) against a remote `rhypedb-server`, over `rhypedb-client`'s binary TCP
//! protocol. Selected only by explicit configuration; the embedded adapter stays
//! the default.
//!
//! Semantics mirror the embedded adapter: the same `CoreError` variant for the
//! same situation (see [`error`]), strict write validation against the canonical
//! schema (see [`literal`]), the same result ordering, and write-conflict
//! retries with the same bound. Where the remote protocol cannot express an
//! operation at the pinned rhypedb rev, the adapter returns an explicit
//! `CoreError::Store` naming the gap rather than approximating:
//!
//!   * **ambiguous links** — `link`/`unlink` on a relation whose source type has
//!     several relations to the same target type (`Page.parent`,
//!     `MenuItem.parent`) fail; the query language picks the relation by target
//!     type. Lifted by rhypedb#68.
//!   * **write origins** — the wire protocol carries no write origin, so the
//!     remote `ContentWriter`'s writes are UNTAGGED (no `PLUGIN_ORIGIN`). The
//!     server refuses to load a `content:write` plugin in remote mode for that
//!     reason. Lifted by rhypedb#62.
//!   * **`vector_search` with `restrict`** — no id-set form for `.similar`.
//!   * **values outside the grammar** — `u64` above `i64::MAX`, non-finite
//!     floats, out-of-range `DateTime`, and `Bytes` filter predicates.
//!   * **`Json(null)`** — the grammar's `null` is a field-level Null and a JSON
//!     literal must be a container, so a top-level
//!     `Value::Json(serde_json::Value::Null)` cannot be written; it is refused
//!     rather than stored as `Value::Null` (the embedded store round-trips it).
//!
//! Upstream behaviours the adapter inherits rather than works around:
//! `get_many` loops single gets (a batched `Type.get_many([ids])` is
//! rhypedb#63); the server enqueues vectorize work only for writes that answer
//! with a single object, so `create` and `update` are embedded but objects
//! written by `create_batch` are not until rhypedb#69 (fixing #64) lands — no
//! production write path batches; link/unlink publish no change events
//! (rhypedb#66, on the embedded engine too) — the admin writers already end
//! every link mutation with a settling Update of the object (the
//! "eventless-link touch" in `ferropress-http`'s admin terms/menus/pages), and
//! this adapter relies on nothing beyond that; subscriptions carry no keepalive
//! (rhypedb#71), so each change feed proves its own subscription live with a
//! heartbeat it writes and must receive back (the `canary` module), using the
//! schema's `FeedHeartbeat` type.

mod canary;
mod conn;
mod content_ports;
mod convert;
mod error;
mod feed_filter;
mod heartbeat;
mod literal;
mod query;
mod reconnect;
mod retry;
mod schema_check;
mod store_impl;
mod subscribe;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ferropress_core::error::{CoreError, Result};
use rhypedb_client::AsyncClient;

use crate::conn::{AsyncPool, SyncConn, client_config};
use crate::reconnect::Reconnect;

/// Tunables for [`RemoteStore::connect`]. The defaults suit a server on the same
/// network; every field is a bound, never an open-ended wait.
#[derive(Debug, Clone)]
pub struct RemoteOptions {
    /// Total time `connect` keeps retrying an unreachable or starting server
    /// before failing loudly.
    pub connect_deadline: Duration,
    /// Bound on each TCP connect.
    pub connect_timeout: Duration,
    /// Bound on each request's socket read/write; a server silent for longer is
    /// treated as a failed connection.
    pub request_timeout: Duration,
    /// Async connections kept for the `RhypeStore` port.
    pub pool_size: usize,
    /// First delay before redialling a dropped connection (a request's, after
    /// its immediate first redial, or the change feed's subscription).
    pub reconnect_initial: Duration,
    /// Cap on the (doubling) redial delay.
    pub reconnect_max: Duration,
    /// How long one request keeps redialling a server that went away (e.g.
    /// restarting under a running app) before failing `Unavailable`. The change
    /// feed has no such bound: it redials for as long as the store lives.
    pub reconnect_deadline: Duration,
    /// How often each change feed runs its end-to-end canary (see the
    /// `subscribe` module docs): it rewrites its heartbeat row and requires the
    /// change event to arrive on its own subscription. Keep it below the idle
    /// timeout of every NAT or load balancer on the path to the server (an AWS
    /// NLB drops idle flows after 350s): the heartbeat event is also what keeps
    /// an otherwise quiet subscription flow from being reaped. A redial on the
    /// request side runs a canary round at once as well.
    pub canary_interval: Duration,
    /// How long a written heartbeat's change event may take to arrive on the
    /// subscription. Past it the subscription is presumed cut off: the feed
    /// resubscribes and emits `Resync`.
    pub canary_timeout: Duration,
    /// Heartbeat rows not rewritten for this long belong to feeds that are gone
    /// (their process died without deleting its row); each canary round deletes
    /// them. Must exceed `canary_interval + canary_timeout`, with room for clock
    /// skew between instances: a live feed's row deleted by mistake is only
    /// recreated, but each mistake costs a round trip.
    pub canary_stale_after: Duration,
}

impl Default for RemoteOptions {
    fn default() -> Self {
        Self {
            connect_deadline: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(30),
            pool_size: 8,
            reconnect_initial: Duration::from_millis(100),
            reconnect_max: Duration::from_secs(5),
            reconnect_deadline: Duration::from_secs(30),
            canary_interval: Duration::from_secs(60),
            canary_timeout: Duration::from_secs(10),
            canary_stale_after: Duration::from_secs(600),
        }
    }
}

impl RemoteOptions {
    /// Refuse settings the change feed cannot run with: a zero canary period
    /// would spin, and a stale-row bound that does not outlast one canary round
    /// would delete live feeds' heartbeats.
    fn validate(&self) -> Result<()> {
        if self.canary_interval.is_zero() || self.canary_timeout.is_zero() {
            return Err(CoreError::Validation(
                "RemoteOptions: canary_interval and canary_timeout must be non-zero".to_owned(),
            ));
        }
        let round = self.canary_interval + self.canary_timeout;
        if self.canary_stale_after <= round {
            return Err(CoreError::Validation(format!(
                "RemoteOptions: canary_stale_after ({:?}) must exceed canary_interval + \
                 canary_timeout ({round:?})",
                self.canary_stale_after
            )));
        }
        Ok(())
    }
}

/// A connected remote store. Cheap to share behind an `Arc`.
pub struct RemoteStore {
    pool: Arc<AsyncPool>,
    sync: SyncConn,
    opts: RemoteOptions,
    /// Dropped with the store; every change-feed task watches it and ends (and
    /// so ends its stream) when the store goes away — and only then.
    alive: tokio::sync::watch::Sender<()>,
}

impl RemoteStore {
    /// Connect to the rhypedb server at `addr` (its binary TCP port,
    /// `host:port`), verify it serves exactly Ferropress's schema (read from its
    /// HTTP API at `http_base`, e.g. `http://db.internal:7000`), and return the
    /// store.
    ///
    /// An unreachable or still-starting server is retried with backoff for up to
    /// [`RemoteOptions::connect_deadline`]; after that this fails with
    /// `CoreError::Unavailable` naming the address and the last error. A schema
    /// mismatch fails immediately with a per-type, per-field diff.
    ///
    /// Options that cannot work (see [`RemoteOptions::canary_stale_after`]) fail
    /// with `CoreError::Validation` before anything is dialled.
    pub async fn connect(addr: &str, http_base: &str, opts: RemoteOptions) -> Result<Self> {
        opts.validate()?;
        let deadline = Instant::now() + opts.connect_deadline;
        let first = dial_until(addr, &opts, deadline).await?;
        let left = deadline.saturating_duration_since(Instant::now());
        schema_check::verify_async(http_base, &opts, left).await?;
        let reconnect = Arc::new(Reconnect::new(http_base.to_owned(), opts.clone()));
        let (alive, _) = tokio::sync::watch::channel(());
        Ok(Self {
            pool: Arc::new(AsyncPool::new(
                addr.to_owned(),
                &opts,
                first,
                Arc::clone(&reconnect),
            )),
            sync: SyncConn::new(addr.to_owned(), &opts, reconnect),
            opts,
            alive,
        })
    }

    pub(crate) fn pool(&self) -> &Arc<AsyncPool> {
        &self.pool
    }

    pub(crate) fn sync_conn(&self) -> &SyncConn {
        &self.sync
    }
}

/// Dial and ping until it works or `deadline` passes.
async fn dial_until(addr: &str, opts: &RemoteOptions, deadline: Instant) -> Result<AsyncClient> {
    let config = client_config(opts);
    let mut delay = opts.reconnect_initial;
    loop {
        let attempt = async {
            let client = AsyncClient::connect_with(addr, &config).await?;
            client.ping().await?;
            Ok::<_, rhypedb_client::Error>(client)
        };
        let last = match attempt.await {
            Ok(client) => return Ok(client),
            Err(e) => e,
        };
        let now = Instant::now();
        if now >= deadline {
            return Err(CoreError::Unavailable(format!(
                "could not reach rhypedb at {addr} within {:?}: {last}",
                opts.connect_deadline
            )));
        }
        tracing::warn!(%addr, error = %last, "rhypedb not reachable yet; retrying");
        tokio::time::sleep(delay.min(deadline - now)).await;
        delay = (delay * 2).min(opts.reconnect_max);
    }
}
