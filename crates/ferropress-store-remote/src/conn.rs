//! Connection management: a small pool of async connections for the
//! `RhypeStore` port and one sync connection for the plugin ports.
//!
//! A rhypedb-client connection serializes its requests and latches itself dead
//! after any mid-flight I/O error (its framing may be desynced). So:
//!
//!   * the async side lets at most [`RemoteOptions::pool_size`] requests run at
//!     once (a semaphore) and keeps the healthy connections they return in an
//!     idle list. A request takes whichever permit frees first, then an idle
//!     connection or, if there is none, a fresh dial. A connection that failed
//!     is dropped rather than returned;
//!   * a failed request is retried per [`crate::retry`]: redialling with
//!     bounded backoff while the server is down, but never re-sending a write
//!     whose connection dropped mid-flight;
//!   * a pooled connection may have died while idle (the server restarted or
//!     the peer reset it) without the client noticing until its next request.
//!     A read on it just fails over, but a write would surface "outcome
//!     unknown" although the server never saw it. So before a write goes out
//!     on a *reused* connection, that connection is validated with a ping; a
//!     failed ping drops it and the write is sent on a freshly dialled one.
//!     Only a connection dropping between the ping and the write's reply then
//!     leaves the outcome genuinely unknown;
//!   * every transport failure is reported to [`Reconnect`], and every dial
//!     passes its check before the new connection is used: after a failure,
//!     the schema is verified again and each change feed runs a canary round
//!     (which resyncs only if the feed's subscription no longer delivers);
//!   * each connection remembers the [`Reconnect`] generation it was dialled
//!     in. Once a later recovery has happened (anywhere: a request, the feed),
//!     an idle connection from before it is retired unused, as it may lead to
//!     the server that went away. Using it would only fail and count as a new
//!     transport failure, costing another schema check for one outage.

use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Instant;

use ferropress_core::error::{CoreError, Result};
use rhypedb_client::{
    AsyncClient, Client, ClientConfig, QueryResult, Transaction, TransactionResult,
};
use tokio::sync::Semaphore;

use crate::RemoteOptions;
use crate::error::Failure;
use crate::reconnect::Reconnect;
use crate::retry::{Attempts, Backoff, Idempotency, Next};

pub(crate) fn client_config(opts: &RemoteOptions) -> ClientConfig {
    ClientConfig {
        connect_timeout: Some(opts.connect_timeout),
        read_timeout: Some(opts.request_timeout),
        write_timeout: Some(opts.request_timeout),
        // Liveness is this adapter's own business: each change feed proves it
        // end to end with a canary round (`canary.rs`), and a request's
        // timeouts bound every query. So no TCP keepalive, and no protocol
        // heartbeat on subscriptions (the client's default would ask for
        // one): either would add a second, differently-timed way for a feed to
        // fail that the reconnect logic was not built around.
        keepalive: None,
        subscription_heartbeat: None,
    }
}

/// A connection and the [`Reconnect`] generation it was dialled in.
struct Tagged<C> {
    client: C,
    generation: u64,
}

/// What one pooled request sends, and what it gets back.
trait Request {
    type Reply;
    fn send<'c>(
        &'c self,
        client: &'c AsyncClient,
    ) -> impl std::future::Future<Output = rhypedb_client::Result<Self::Reply>> + Send + 'c;
}

/// A query in the query language.
struct Query<'a>(&'a str);

impl Request for Query<'_> {
    type Reply = QueryResult;
    fn send<'c>(
        &'c self,
        client: &'c AsyncClient,
    ) -> impl std::future::Future<Output = rhypedb_client::Result<QueryResult>> + Send + 'c {
        client.query(self.0)
    }
}

/// A write transaction (the `Transaction` frame).
struct Txn<'a>(&'a Transaction);

impl Request for Txn<'_> {
    type Reply = TransactionResult;
    fn send<'c>(
        &'c self,
        client: &'c AsyncClient,
    ) -> impl std::future::Future<Output = rhypedb_client::Result<TransactionResult>> + Send + 'c
    {
        client.transaction(self.0)
    }
}

/// A read of the server's head version (the `HeadVersion` frame).
struct Head;

impl Request for Head {
    type Reply = u64;
    fn send<'c>(
        &'c self,
        client: &'c AsyncClient,
    ) -> impl std::future::Future<Output = rhypedb_client::Result<u64>> + Send + 'c {
        client.head_version()
    }
}

/// The async connection pool behind `RhypeStore`.
pub(crate) struct AsyncPool {
    addr: String,
    config: ClientConfig,
    backoff: Backoff,
    /// One permit per connection the pool may have in use at once.
    permits: Semaphore,
    /// Healthy connections not in use. Never longer than the permit count.
    idle: StdMutex<Vec<Tagged<AsyncClient>>>,
    reconnect: Arc<Reconnect>,
}

impl AsyncPool {
    /// A pool whose idle list starts with an already-verified connection.
    pub(crate) fn new(
        addr: String,
        opts: &RemoteOptions,
        first: AsyncClient,
        reconnect: Arc<Reconnect>,
    ) -> Self {
        let first = Tagged {
            client: first,
            generation: reconnect.generation(),
        };
        Self {
            addr,
            config: client_config(opts),
            backoff: Backoff::from_options(opts),
            permits: Semaphore::new(opts.pool_size.max(1)),
            idle: StdMutex::new(vec![first]),
            reconnect,
        }
    }

    pub(crate) fn addr(&self) -> &str {
        &self.addr
    }

    pub(crate) fn reconnect(&self) -> &Arc<Reconnect> {
        &self.reconnect
    }

    /// An idle connection from the current generation, retiring older ones.
    fn take_idle(&self) -> Option<Tagged<AsyncClient>> {
        let current = self.reconnect.generation();
        // A poisoned lock is recovered: the list only holds handles.
        let mut idle = self.idle.lock().unwrap_or_else(|p| p.into_inner());
        idle.retain(|c| c.generation == current);
        idle.pop()
    }

    fn put_idle(&self, conn: Tagged<AsyncClient>) {
        let mut idle = self.idle.lock().unwrap_or_else(|p| p.into_inner());
        idle.push(conn);
    }

    async fn attempt<R: Request>(
        &self,
        request: &R,
        idem: Idempotency,
    ) -> std::result::Result<R::Reply, Failure> {
        // Whichever in-flight request finishes first frees the permit this one
        // waits for. The semaphore is never closed.
        let _permit =
            self.permits.acquire().await.map_err(|e| {
                Failure::Core(CoreError::Store(format!("connection pool closed: {e}")))
            })?;
        // A reused connection is validated before a write (module docs).
        let reused = match self.take_idle() {
            Some(c) if idem == Idempotency::Write => match c.client.ping().await {
                Ok(()) => Some(c),
                Err(_) => {
                    self.reconnect.transport_failed();
                    None
                }
            },
            other => other,
        };
        let conn = match reused {
            Some(c) => c,
            None => self.dial_tagged().await?,
        };
        let result = request
            .send(&conn.client)
            .await
            .map_err(Failure::from_client);
        if matches!(result, Err(Failure::Transport { .. })) {
            // Latched dead: dropped here, redialled by a later request.
            self.reconnect.transport_failed();
        } else {
            self.put_idle(conn);
        }
        result
    }

    /// Run one query with the retry policy above. Untagged: the async
    /// `RhypeStore` writes carry no origin, as on the embedded store.
    pub(crate) async fn query(&self, text: &str, idem: Idempotency) -> Result<QueryResult> {
        self.request(&Query(text), idem).await
    }

    /// Commit one write transaction with the retry policy above (a write: it
    /// is re-sent only when it certainly did not reach the server, or the
    /// server reports a write conflict, which commits nothing and whose guards
    /// are decided again on the re-run).
    pub(crate) async fn transaction(&self, tx: &Transaction) -> Result<TransactionResult> {
        self.request(&Txn(tx), Idempotency::Write).await
    }

    /// Read the server's head version with the retry policy above (a read: re-sent
    /// freely).
    pub(crate) async fn head_version(&self) -> Result<u64> {
        self.request(&Head, Idempotency::Read).await
    }

    async fn request<R: Request>(&self, request: &R, idem: Idempotency) -> Result<R::Reply> {
        let mut attempts = Attempts::new(self.backoff);
        loop {
            match self.attempt(request, idem).await {
                Ok(r) => return Ok(r),
                Err(f) => match attempts.after(f, idem, Instant::now()) {
                    Next::Retry { backoff } => {
                        if let Some(d) = backoff {
                            tokio::time::sleep(d).await;
                        }
                    }
                    Next::Fail(f) => return Err(f.into_core(&self.addr)),
                },
            }
        }
    }

    /// Dial a connection and pass the [`Reconnect`] check, as a [`Failure`]:
    /// a failed dial is a transport failure (recorded); a failed schema
    /// re-check is final.
    async fn dial_tagged(&self) -> std::result::Result<Tagged<AsyncClient>, Failure> {
        let client = match AsyncClient::connect_with(self.addr.as_str(), &self.config).await {
            Ok(c) => c,
            Err(e) => {
                self.reconnect.transport_failed();
                return Err(Failure::from_client(e));
            }
        };
        self.reconnect
            .after_dial_async()
            .await
            .map_err(Failure::Core)?;
        Ok(Tagged {
            client,
            generation: self.reconnect.generation(),
        })
    }

    /// Dial a fresh standalone client, checked like a pooled one (the
    /// subscription task uses one per subscribe, as rhypedb dedicates a
    /// connection to each subscription).
    pub(crate) async fn dial(&self) -> Result<AsyncClient> {
        match self.dial_tagged().await {
            Ok(conn) => Ok(conn.client),
            Err(f) => Err(f.into_core(&self.addr)),
        }
    }
}

/// The single blocking connection behind the plugin host's sync ports
/// (`ContentReader`, `ContentWriter`, `PluginSettingsReader`). Those are called
/// from blocking contexts, as the embedded adapter's are; it is dialled lazily
/// on first use and re-dialled after a failure, or once a later generation
/// has begun (module docs).
pub(crate) struct SyncConn {
    addr: String,
    config: ClientConfig,
    backoff: Backoff,
    client: StdMutex<Option<Tagged<Client>>>,
    reconnect: Arc<Reconnect>,
}

impl SyncConn {
    pub(crate) fn new(addr: String, opts: &RemoteOptions, reconnect: Arc<Reconnect>) -> Self {
        Self {
            addr,
            config: client_config(opts),
            backoff: Backoff::from_options(opts),
            client: StdMutex::new(None),
            reconnect,
        }
    }

    fn attempt(
        &self,
        text: &str,
        idem: Idempotency,
        origin: Option<u64>,
    ) -> std::result::Result<QueryResult, Failure> {
        // Recover a poisoned lock: the guarded value is just a connection handle,
        // and a failed connection is dropped below anyway.
        let mut slot = self.client.lock().unwrap_or_else(|p| p.into_inner());
        let current = self.reconnect.generation();
        let held = slot.take().filter(|c| c.generation == current);
        // A reused connection is validated before a write (module docs).
        let reused = match held {
            Some(c) if idem == Idempotency::Write => match c.client.ping() {
                Ok(()) => Some(c),
                Err(_) => {
                    self.reconnect.transport_failed();
                    None
                }
            },
            other => other,
        };
        let conn = match reused {
            Some(c) => c,
            None => {
                let client =
                    Client::connect_with(self.addr.as_str(), &self.config).map_err(|e| {
                        self.reconnect.transport_failed();
                        Failure::from_client(e)
                    })?;
                self.reconnect.after_dial().map_err(Failure::Core)?;
                Tagged {
                    client,
                    generation: self.reconnect.generation(),
                }
            }
        };
        let result = conn
            .client
            .query_with_origin(text, origin)
            .map_err(Failure::from_client);
        if matches!(result, Err(Failure::Transport { .. })) {
            self.reconnect.transport_failed();
        } else {
            *slot = Some(conn);
        }
        result
    }

    /// Run one untagged query with the retry policy.
    pub(crate) fn query(&self, text: &str, idem: Idempotency) -> Result<QueryResult> {
        self.run(text, idem, None)
    }

    /// Run one write, stamping `origin` on every change event it produces
    /// (rhypedb's `ExecuteWithOrigin`/`QueryWithOrigin` frames), exactly as the
    /// embedded engine's `*_with_origin` verbs do. A subscriber filtering with
    /// `exclude_origin = origin` never sees it. Links and unlinks put no event
    /// on the port's feed, tagged or not (`RhypeStore::subscribe`).
    pub(crate) fn write_with_origin(&self, text: &str, origin: u64) -> Result<QueryResult> {
        self.run(text, Idempotency::Write, Some(origin))
    }

    fn run(&self, text: &str, idem: Idempotency, origin: Option<u64>) -> Result<QueryResult> {
        let mut attempts = Attempts::new(self.backoff);
        loop {
            match self.attempt(text, idem, origin) {
                Ok(r) => return Ok(r),
                Err(f) => match attempts.after(f, idem, Instant::now()) {
                    Next::Retry { backoff } => {
                        if let Some(d) = backoff {
                            std::thread::sleep(d);
                        }
                    }
                    Next::Fail(f) => return Err(f.into_core(&self.addr)),
                },
            }
        }
    }
}

/// The one object a point query answers with. A create or update answers
/// `Single`; `T.get(id)` answers a one-row list (its source is a row set that
/// later steps could extend), so both shapes are accepted, but a list of any
/// other length is a protocol surprise.
pub(crate) fn one_object(what: &str, got: QueryResult) -> Result<rhypedb_wire::object::Object> {
    match got {
        QueryResult::Single(o) => Ok(o),
        QueryResult::Objects(mut v) if v.len() == 1 => Ok(v.remove(0)),
        other => Err(shape_error(what, &other)),
    }
}

/// An unexpected result shape for a query (a protocol-level surprise, never a
/// domain error).
pub(crate) fn shape_error(what: &str, got: &QueryResult) -> CoreError {
    let shape = match got {
        QueryResult::Objects(v) if v.len() == 1 => "a list of one",
        QueryResult::Objects(_) => "a list",
        QueryResult::Scored(_) => "a ranked list",
        QueryResult::Single(_) => "a single object",
        QueryResult::Done => "no result",
        QueryResult::Page { .. } => "a page",
        QueryResult::Transaction(_) => "a transaction result",
    };
    CoreError::Store(format!("{what}: unexpected result shape ({shape})"))
}
