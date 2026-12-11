//! The edge PORTS: `SecretStore`, `BlobStore`, `Scheduler`, `CertSource`.
//!
//! House rule (PORT memory): traits stay *engine-shaped, not host-shaped*. No
//! `project_id` parameter on `SecretStore`, no DNS-01 challenge on `CertSource`,
//! no trigger header on `Scheduler` — those are jkbase-isms that would leak a
//! specific host's shape into the abstraction. Each port has exactly ONE
//! baseline adapter in the workspace today (env, localfs, tokio-cron,
//! no-op/acme); jkbase/S3/etc. adapters are deferred until a real second target
//! exists.

use std::future::Future;
use std::pin::Pin;

use async_trait::async_trait;

use crate::error::Result;

/// A boxed, `Send`, type-erased future — core's own alias.
///
/// We define this locally rather than importing it: `futures_core` does NOT
/// expose a `BoxFuture` (only `stream::BoxStream`), and `futures_util`'s
/// `BoxFuture` would mean pulling that whole crate into `ferropress-core`'s
/// otherwise-tiny dependency surface. The alias is two lines; keeping core lean
/// is worth more than the re-use. `ScheduledJob` below is the one public user.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// ---------------------------------------------------------------------------
// SecretStore
// ---------------------------------------------------------------------------

/// A logical reference to a secret (e.g. `"SMTP_PASSWORD"`). Opaque newtype so
/// secret names don't get confused with their values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SecretRef(pub String);

/// Read-only access to deployment secrets. Baseline adapter:
/// `ferropress-secrets-env` (process env + dotenv).
#[async_trait]
pub trait SecretStore: Send + Sync + 'static {
    /// Fetch a secret value, or `Unavailable` if unset.
    async fn get(&self, key: &SecretRef) -> Result<String>;

    /// Fetch a secret if present (None when simply absent — distinct from an
    /// error fetching it).
    async fn try_get(&self, key: &SecretRef) -> Result<Option<String>>;
}

// ---------------------------------------------------------------------------
// BlobStore
// ---------------------------------------------------------------------------

/// A content-addressed-or-pathed key for a blob (media original, a rendered
/// HTML page, etc.). The store decides the namespacing; callers treat it opaque.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlobKey(pub String);

/// Binary object storage for media originals AND prerendered HTML output.
/// Baseline adapter: `ferropress-blob-localfs`. Bytes never live in the DB —
/// the DB stores the `BlobKey`.
#[async_trait]
pub trait BlobStore: Send + Sync + 'static {
    /// Store bytes under `key`, overwriting if present.
    async fn put(&self, key: &BlobKey, bytes: Vec<u8>) -> Result<()>;

    /// Fetch bytes; `NotFound` if absent.
    async fn get(&self, key: &BlobKey) -> Result<Vec<u8>>;

    /// Delete a blob (idempotent — deleting a missing key is Ok).
    async fn delete(&self, key: &BlobKey) -> Result<()>;

    /// Whether a blob exists (cheap existence check for the serve cache).
    async fn exists(&self, key: &BlobKey) -> Result<bool>;

    /// Bulk-delete the whole SUBTREE under `prefix` — the cache's bulk-eviction
    /// primitive (e.g. "evict every term-archive page"). Idempotent: a prefix
    /// with nothing under it is Ok.
    ///
    /// `prefix` is SEGMENT-ALIGNED, not a raw string prefix: it names a subtree
    /// of the slash-delimited key space (an optional trailing `/` is tolerated
    /// and means the same thing). `a/b` matches the key `a/b` and every
    /// `a/b/…` — never `a/bc`. Key-space note: a key that is a segment-aligned
    /// proper prefix of another key (`a/b` AND `a/b/c`) is not supported by the
    /// port (the localfs adapter cannot represent it); writers must keep leaf
    /// keys and subtree namespaces disjoint, as the serve cache layout does.
    async fn delete_prefix(&self, prefix: &BlobKey) -> Result<()>;

    /// Every key currently stored in the subtree under `prefix` (same
    /// segment-aligned matching as [`delete_prefix`](Self::delete_prefix)),
    /// sorted for determinism. An empty subtree is `Ok(vec![])`, not an error.
    /// A tombstoned cell (see below) is not stored bytes and is not listed.
    /// Intended for diagnostics and targeted re-walks, not the hot path.
    async fn list_prefix(&self, prefix: &BlobKey) -> Result<Vec<BlobKey>>;

    // -- Versioned cells ---------------------------------------------------
    //
    // A cache that several writers fill (request-path renders, change-driven
    // regeneration, on one or many servers sharing this store) needs writes
    // that cannot replace something newer. A *cell* is a key written through
    // `put_versioned`: it holds bytes or a *tombstone*, and the
    // [`CellVersion`] it was written at. A key holding a plain `put` blob
    // counts as a cell holding those bytes at `CellVersion::ZERO`.
    //
    // A prefix can also carry floors, of two kinds. The floor of a kind
    // covering a key is the highest floor of that kind set on any prefix
    // containing it (segment-aligned, as for `delete_prefix`).
    //
    //   * An *invalidation floor* (`invalidate_prefix`) hides every cell
    //     below it and refuses every write below it. It stands in for
    //     tombstones on every key of the subtree, written or not, so a subtree
    //     is invalidated without enumerating it. An adapter may leave hidden
    //     cells stored until `compact_tombstones` removes them; no read sees
    //     them.
    //   * A *compaction floor* (`compact_tombstones`) refuses every write
    //     below it but hides nothing: it stands in for the tombstones
    //     compaction removed.
    //
    // A write is refused below either floor covering its key.
    //
    // `get`, `exists` and `list_prefix` see a cell's bytes, and treat a
    // tombstone, or a cell below the invalidation floor covering it, as
    // absent. The plain `put`, `delete` and `delete_prefix` stay
    // unconditional: they replace or remove cells, tombstones included, and
    // leave floors alone. A plain `put` writes a cell at `CellVersion::ZERO`,
    // so under an invalidation floor above zero it reads as absent.
    //
    // Each versioned operation is atomic with respect to every other
    // versioned operation on the same store, from any process.
    //
    // Every write is durable when it returns: after a crash or power loss a
    // key holds its previous cell or the complete new one, never a torn or
    // empty one, and a floor once returned is never lost.

    /// Write `write` to the cell at `key` at `version`, unless that would
    /// replace something newer. Returns whether it was written.
    ///
    ///   * The cell holds a version above `version`: nothing changes, `false`.
    ///   * `version` is below a floor covering `key` (of either kind): the
    ///     write is refused and the existing cell (no newer than `version`, so
    ///     no newer than what was just refused) is removed, `false`.
    ///   * Otherwise the cell becomes `write` at `version`, `true`. An equal
    ///     version replaces.
    async fn put_versioned(
        &self,
        key: &BlobKey,
        version: CellVersion,
        write: CellWrite,
    ) -> Result<bool>;

    /// Invalidate the subtree under `prefix` (segment-aligned) by raising its
    /// invalidation floor. Returns the invalidation floor now set on `prefix`.
    ///
    ///   * [`PrefixInvalidation::OlderThan`]`(v)`: raise the floor to at least
    ///     `v`, so every cell below `v` reads as absent. Cells at or above `v`
    ///     stay visible.
    ///   * [`PrefixInvalidation::Everything`]`{ newer_than }`: raise the floor
    ///     to the successor of the highest version among `newer_than`, the
    ///     cells in the subtree, and every floor (of either kind) on, under or
    ///     covering `prefix`, so every cell reads as absent. Nothing written
    ///     before the call can be written again afterwards, whatever version
    ///     it carries. A write concurrent with the call may be ordered before
    ///     it (and hidden) or after it (and kept).
    ///   * [`PrefixInvalidation::OlderThanBounded`]`{ older_than, ceiling }`: as
    ///     `OlderThan(older_than)` when no cell in the subtree and no floor on,
    ///     under or covering `prefix` is above `ceiling`; otherwise as
    ///     `Everything { newer_than: older_than }`. A cell written concurrently
    ///     with the call may or may not be counted.
    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> Result<CellVersion>;

    /// Remove every tombstone under `prefix` whose version is below `below`,
    /// raising the prefix's compaction floor to the highest version removed,
    /// and remove any stored cell an invalidation floor hides. This bounds the
    /// subtree's dead weight. Tombstones at or above `below` stay.
    ///
    /// Compaction never lets through a write that was refused before it: each
    /// removed tombstone is replaced by a floor at least as high, and a hidden
    /// cell's invalidation floor stays. Nothing visible changes. It can
    /// refuse writes that would have been accepted (a key that had no
    /// tombstone now sits under the raised floor), which costs a cache fill,
    /// never correctness; the floor stays below `below`, so a writer at or
    /// above `below` is never refused by it.
    async fn compact_tombstones(&self, prefix: &BlobKey, below: CellVersion) -> Result<()>;
}

/// The version a [`BlobStore`] cell is written at. Opaque to the store beyond
/// its total order and [`successor`](Self::successor); the writer decides
/// what the number means.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellVersion(pub u128);

impl CellVersion {
    /// The version of a plain (`put`) blob, and of a store that has seen no
    /// versioned write.
    pub const ZERO: Self = Self(0);

    /// The next version up. Saturates at the maximum, which no writer reaches.
    pub fn successor(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// What [`BlobStore::put_versioned`] writes into a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellWrite {
    /// The cell's bytes.
    Bytes(Vec<u8>),
    /// No bytes: the cell reads as absent, and refuses writes below its version.
    Tombstone,
}

/// How [`BlobStore::invalidate_prefix`] invalidates a subtree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixInvalidation {
    /// Remove the cells below this version; the floor rises to it.
    OlderThan(CellVersion),
    /// Remove every cell; the floor rises above every version seen.
    Everything {
        /// A version the new floor must also exceed.
        newer_than: CellVersion,
    },
    /// [`OlderThan`](Self::OlderThan)`(older_than)`, if every cell and floor on, under or
    /// covering the prefix is at or below `ceiling`; otherwise
    /// [`Everything`](Self::Everything)` { newer_than: older_than }`. For a writer whose
    /// versions follow a source that can go back (a database restored from an older
    /// backup): anything above the ceiling came from a history that is gone, and can no
    /// longer be told apart from current data by its version.
    OlderThanBounded {
        /// The floor the subtree rises to when nothing is above `ceiling`.
        older_than: CellVersion,
        /// The highest version the writer can account for.
        ceiling: CellVersion,
    },
}

// ---------------------------------------------------------------------------
// Scheduler
// ---------------------------------------------------------------------------

/// Handle to a registered schedule, so it can be cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScheduleId(pub u64);

/// Time-based job scheduling — scheduled publishes ("future" status) and
/// periodic rebuilds. Baseline adapter: `ferropress-sched-tokiocron` (an
/// in-process tokio cron loop). The callback is a plain boxed future factory;
/// no trigger metadata leaks in.
#[async_trait]
pub trait Scheduler: Send + Sync + 'static {
    /// Register a job to run at each tick of `cron_expr`. Returns its id.
    async fn schedule(&self, cron_expr: &str, job: ScheduledJob) -> Result<ScheduleId>;

    /// Run `job` once at the given UTC unix-millis instant (scheduled publish).
    async fn schedule_once(&self, at_unix_millis: i64, job: ScheduledJob) -> Result<ScheduleId>;

    /// Cancel a previously-registered schedule.
    async fn cancel(&self, id: ScheduleId) -> Result<()>;
}

/// A unit of scheduled work. Boxed so it is `dyn`-storable; returns a boxed
/// future so adapters can `await` it on their runtime.
pub type ScheduledJob =
    Box<dyn Fn() -> BoxFuture<'static, crate::error::Result<()>> + Send + Sync + 'static>;

// ---------------------------------------------------------------------------
// CertSource
// ---------------------------------------------------------------------------

/// A resolved TLS certificate + private key (PEM), as the HTTP server needs it.
#[derive(Debug, Clone)]
pub struct Certificate {
    pub cert_pem: Vec<u8>,
    pub key_pem: Vec<u8>,
}

/// Source of TLS certificates. Baseline adapter: `ferropress-cert-acme` — either
/// a no-op (Ferropress sits behind a TLS-terminating reverse proxy) or embedded
/// `rustls-acme` (ALPN/HTTP-01). NO DNS-01 / host-coupled challenge surface.
#[async_trait]
pub trait CertSource: Send + Sync + 'static {
    /// Resolve (issuing/renewing as needed) the certificate for `domain`.
    /// Returns `None` in no-op/proxy mode (the server then serves plain HTTP and
    /// lets the proxy terminate TLS).
    async fn certificate(&self, domain: &str) -> Result<Option<Certificate>>;
}
