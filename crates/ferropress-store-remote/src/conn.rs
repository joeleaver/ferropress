//! Connection management: a small pool of async connections for the
//! `RhypeStore` port and one sync connection for the plugin ports.
//!
//! A rhypedb-client connection serializes its requests and latches itself dead
//! after any mid-flight I/O error (its framing may be desynced). So:
//!
//!   * the async side keeps [`RemoteOptions::pool_size`] connections, each in a
//!     slot that is emptied when its connection fails and re-dialled on next use;
//!   * a request is retried on a fresh connection only when that is safe — the
//!     request certainly never reached the server (connect failure, latched-dead
//!     connection), or it is a read ([`Idempotency::Read`]) whose repeat cannot
//!     change anything. A write whose connection dropped mid-flight is NOT
//!     repeated (it may have committed); it fails `Unavailable` saying so;
//!   * an engine write conflict means the write did not commit, so it is
//!     re-run with a short linear backoff, bounded exactly like the embedded
//!     adapter's `retry_write` (8 attempts).

use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ferropress_core::error::{CoreError, Result};
use rhypedb_client::{AsyncClient, Client, ClientConfig, QueryResult};
use tokio::sync::Mutex;

use crate::RemoteOptions;
use crate::error::Failure;

/// Whether a request may be repeated after its connection dropped mid-flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Idempotency {
    /// A read: repeating it is harmless.
    Read,
    /// A write: repeating it after an unknown outcome could apply it twice.
    Write,
}

/// Write-conflict retry bound, matching the embedded adapter's `retry_write`.
const MAX_CONFLICT_ATTEMPTS: u32 = 8;
/// Transport attempts per request (the first try plus one fresh connection).
const MAX_TRANSPORT_ATTEMPTS: u32 = 2;

fn conflict_backoff(attempt: u32) -> Duration {
    Duration::from_millis(2 * u64::from(attempt))
}

/// What the retry loop does after a failed attempt.
enum Next {
    Retry { backoff: Option<Duration> },
    Fail(Failure),
}

/// The shared retry policy, for both the async and the sync connection.
struct Attempts {
    transport: u32,
    conflicts: u32,
}

impl Attempts {
    fn new() -> Self {
        Self {
            transport: 0,
            conflicts: 0,
        }
    }

    fn after(&mut self, failure: Failure, idem: Idempotency) -> Next {
        match failure {
            Failure::WriteConflict if self.conflicts + 1 < MAX_CONFLICT_ATTEMPTS => {
                self.conflicts += 1;
                Next::Retry {
                    backoff: Some(conflict_backoff(self.conflicts)),
                }
            }
            Failure::Transport { sent, .. }
                if self.transport + 1 < MAX_TRANSPORT_ATTEMPTS
                    && (!sent || idem == Idempotency::Read) =>
            {
                self.transport += 1;
                Next::Retry { backoff: None }
            }
            other => Next::Fail(other),
        }
    }
}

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

    async fn attempt(&self, text: &str) -> std::result::Result<QueryResult, Failure> {
        let mut slot = self.acquire().await;
        // Take the connection out while it is in use; it goes back only if it
        // is still healthy, so a latched-dead one is dropped and redialled.
        let client = match slot.take() {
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
        let mut attempts = Attempts::new();
        loop {
            match self.attempt(text).await {
                Ok(r) => return Ok(r),
                Err(f) => match attempts.after(f, idem) {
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
    client: StdMutex<Option<Client>>,
}

impl SyncConn {
    pub(crate) fn new(addr: String, opts: &RemoteOptions) -> Self {
        Self {
            addr,
            config: client_config(opts),
            client: StdMutex::new(None),
        }
    }

    fn attempt(&self, text: &str) -> std::result::Result<QueryResult, Failure> {
        // Recover a poisoned lock: the guarded value is just a connection handle,
        // and a failed connection is dropped below anyway.
        let mut slot = self.client.lock().unwrap_or_else(|p| p.into_inner());
        let client = match slot.take() {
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
        let mut attempts = Attempts::new();
        loop {
            match self.attempt(text) {
                Ok(r) => return Ok(r),
                Err(f) => match attempts.after(f, idem) {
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

/// An unexpected result shape for a query (a protocol-level surprise, never a
/// domain error).
pub(crate) fn shape_error(what: &str, got: &QueryResult) -> CoreError {
    let shape = match got {
        QueryResult::Objects(_) => "a list",
        QueryResult::Scored(_) => "a ranked list",
        QueryResult::Single(_) => "a single object",
        QueryResult::Done => "no result",
    };
    CoreError::Store(format!("{what}: unexpected result shape ({shape})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transport(sent: bool) -> Failure {
        Failure::Transport {
            message: "x".into(),
            sent,
        }
    }

    #[test]
    fn writes_are_never_repeated_after_a_mid_flight_drop() {
        let mut a = Attempts::new();
        assert!(matches!(
            a.after(transport(true), Idempotency::Write),
            Next::Fail(_)
        ));
        // ...but a write that never left (connect failure) is retried once.
        let mut a = Attempts::new();
        assert!(matches!(
            a.after(transport(false), Idempotency::Write),
            Next::Retry { .. }
        ));
        assert!(matches!(
            a.after(transport(false), Idempotency::Write),
            Next::Fail(_)
        ));
    }

    #[test]
    fn reads_retry_once_on_a_fresh_connection() {
        let mut a = Attempts::new();
        assert!(matches!(
            a.after(transport(true), Idempotency::Read),
            Next::Retry { .. }
        ));
        assert!(matches!(
            a.after(transport(true), Idempotency::Read),
            Next::Fail(_)
        ));
    }

    #[test]
    fn write_conflicts_retry_with_the_embedded_bound() {
        let mut a = Attempts::new();
        for _ in 1..MAX_CONFLICT_ATTEMPTS {
            assert!(matches!(
                a.after(Failure::WriteConflict, Idempotency::Write),
                Next::Retry { backoff: Some(_) }
            ));
        }
        assert!(matches!(
            a.after(Failure::WriteConflict, Idempotency::Write),
            Next::Fail(Failure::WriteConflict)
        ));
    }
}
