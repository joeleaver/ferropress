//! Connection management: a small pool of async connections for the
//! `RhypeStore` port and one sync connection for the plugin ports.
//!
//! A rhypedb-client connection serializes its requests and latches itself dead
//! after any mid-flight I/O error (its framing may be desynced). So:
//!
//!   * the async side keeps [`RemoteOptions::pool_size`] connections, each in a
//!     slot that is emptied when its connection fails and re-dialled on next use;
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
//!     leaves the outcome genuinely unknown.

use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ferropress_core::error::{CoreError, Result};
use rhypedb_client::{AsyncClient, Client, ClientConfig, QueryResult};
use tokio::sync::Mutex;

use crate::RemoteOptions;
use crate::error::Failure;
use crate::retry::{Attempts, Backoff, Idempotency, Next};

pub(crate) fn client_config(opts: &RemoteOptions) -> ClientConfig {
    ClientConfig {
        connect_timeout: Some(opts.connect_timeout),
        read_timeout: Some(opts.request_timeout),
        write_timeout: Some(opts.request_timeout),
    }
}

/// The async connection pool behind `RhypeStore`.
pub(crate) struct AsyncPool {
    addr: String,
    config: ClientConfig,
    backoff: Backoff,
    slots: Vec<Mutex<Option<AsyncClient>>>,
    next: AtomicUsize,
}

impl AsyncPool {
    /// A pool whose first slot holds an already-verified connection.
    pub(crate) fn new(addr: String, opts: &RemoteOptions, first: AsyncClient) -> Self {
        let mut slots: Vec<Mutex<Option<AsyncClient>>> = (0..opts.pool_size.max(1))
            .map(|_| Mutex::new(None))
            .collect();
        slots[0] = Mutex::new(Some(first));
        Self {
            addr,
            config: client_config(opts),
            backoff: Backoff::from_options(opts),
            slots,
            next: AtomicUsize::new(0),
        }
    }

    pub(crate) fn addr(&self) -> &str {
        &self.addr
    }

    /// Lock a slot: the first free one starting at a rotating index, or (all
    /// busy) wait for the one at that index.
    async fn acquire(&self) -> tokio::sync::MutexGuard<'_, Option<AsyncClient>> {
        let n = self.slots.len();
        let start = self.next.fetch_add(1, Ordering::Relaxed) % n;
        for i in 0..n {
            if let Ok(guard) = self.slots[(start + i) % n].try_lock() {
                return guard;
            }
        }
        self.slots[start].lock().await
    }

    async fn attempt(
        &self,
        text: &str,
        idem: Idempotency,
    ) -> std::result::Result<QueryResult, Failure> {
        let mut slot = self.acquire().await;
        // Take the connection out while it is in use; it goes back only if it
        // is still healthy, so a latched-dead one is dropped and redialled.
        // A reused connection is validated before a write (module docs).
        let reused = match slot.take() {
            Some(c) if idem == Idempotency::Write => c.ping().await.ok().map(|()| c),
            other => other,
        };
        let client = match reused {
            Some(c) => c,
            None => AsyncClient::connect_with(self.addr.as_str(), &self.config)
                .await
                .map_err(Failure::from_client)?,
        };
        let result = client.query(text).await.map_err(Failure::from_client);
        if !matches!(result, Err(Failure::Transport { .. })) {
            *slot = Some(client);
        }
        result
    }

    /// Run one query with the retry policy above.
    pub(crate) async fn query(&self, text: &str, idem: Idempotency) -> Result<QueryResult> {
        let mut attempts = Attempts::new(self.backoff);
        loop {
            match self.attempt(text, idem).await {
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

    /// Dial a fresh standalone client (the subscription task uses one per
    /// subscribe, as rhypedb dedicates a connection to each subscription).
    pub(crate) async fn dial(&self) -> Result<AsyncClient> {
        AsyncClient::connect_with(self.addr.as_str(), &self.config)
            .await
            .map_err(|e| Failure::from_client(e).into_core(&self.addr))
    }
}

/// The single blocking connection behind the plugin host's sync ports
/// (`ContentReader`, `ContentWriter`, `PluginSettingsReader`). Those are called
/// from blocking contexts, as the embedded adapter's are; it is dialled lazily
/// on first use and re-dialled after a failure.
pub(crate) struct SyncConn {
    addr: String,
    config: ClientConfig,
    backoff: Backoff,
    client: StdMutex<Option<Client>>,
}

impl SyncConn {
    pub(crate) fn new(addr: String, opts: &RemoteOptions) -> Self {
        Self {
            addr,
            config: client_config(opts),
            backoff: Backoff::from_options(opts),
            client: StdMutex::new(None),
        }
    }

    fn attempt(&self, text: &str, idem: Idempotency) -> std::result::Result<QueryResult, Failure> {
        // Recover a poisoned lock: the guarded value is just a connection handle,
        // and a failed connection is dropped below anyway.
        let mut slot = self.client.lock().unwrap_or_else(|p| p.into_inner());
        // A reused connection is validated before a write (module docs).
        let reused = match slot.take() {
            Some(c) if idem == Idempotency::Write => c.ping().ok().map(|()| c),
            other => other,
        };
        let client = match reused {
            Some(c) => c,
            None => Client::connect_with(self.addr.as_str(), &self.config)
                .map_err(Failure::from_client)?,
        };
        let result = client.query(text).map_err(Failure::from_client);
        if !matches!(result, Err(Failure::Transport { .. })) {
            *slot = Some(client);
        }
        result
    }

    pub(crate) fn query(&self, text: &str, idem: Idempotency) -> Result<QueryResult> {
        let mut attempts = Attempts::new(self.backoff);
        loop {
            match self.attempt(text, idem) {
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
    };
    CoreError::Store(format!("{what}: unexpected result shape ({shape})"))
}
