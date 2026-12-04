//! # ferropress-store-embedded
//!
//! The embedded rhypedb adapter. This is the ONE crate permitted to know rhypedb
//! exists; everything above it speaks the `ferropress-core::RhypeStore` port.
//!
//! Responsibilities:
//!   * Open the embedded engine (`Database::open_with_options`) on the canonical
//!     schema from `ferropress-schema-sdl`.
//!   * Refuse semantic search. `vector_search` answers
//!     [`CoreError::Unavailable`](ferropress_core::CoreError::Unavailable) at once
//!     and never calls into the ONNX runtime: with no runtime loadable, ort
//!     deadlocks re-entrantly on its first call (rhypedb#70), so a query that
//!     embedded its text in-process hung its request forever and pinned a
//!     blocking thread. Nothing tells in-process whether a runtime is loadable
//!     without calling into ort, so this store builds no `Vectorizer` and
//!     attaches none (`Database::attach_vectorizer`, rhypedb#69), and content
//!     written through it is not embedded. Semantic search runs on the remote
//!     store, where rhypedb-server embeds.
//!   * Implement `RhypeStore` by wrapping the engine's *synchronous* verbs in
//!     `tokio::task::spawn_blocking`, and bridging the synchronous
//!     `mpsc::Receiver<ChangeEvent>` change feed into an async `Stream` via a
//!     dedicated forwarder thread.
//!
//! Translation between rhypedb's value types and core's lives in `convert`.

// Private: these modules name rhypedb types, so they must NOT be reachable
// through this crate's public API — that is the whole point of the membrane.
// The only public escape hatch is `AdapterError`, re-exported below.
mod content_reader;
mod content_writer;
mod convert;
mod error;
mod plugin_settings;
mod store_impl;
mod txn;

use std::path::Path;
use std::sync::Arc;

use rhypedb_engine::database::{Database, OpenOptions};

use ferropress_core::Result as CoreResult;

pub use error::AdapterError;

/// The embedded store handle: the engine `Arc<Database>`, with no vectorizer
/// (see the crate docs for why semantic search is refused here).
pub struct EmbeddedStore {
    db: Arc<Database>,
    /// Serializes the read-modify-write in the `content:write` [`ContentWriter::set_meta`]
    /// path so two concurrent plugin meta-writes to the SAME object can't lose each
    /// other's keys (each reads the whole `meta`, edits its own sub-object, and
    /// writes the whole `meta` back — last-writer-wins without this). Held only
    /// across that one get+update; the normal async write path never takes it.
    meta_write_lock: std::sync::Mutex<()>,
}

impl EmbeddedStore {
    /// Open (or create) the Ferropress database under `data_dir`.
    ///
    /// Opens with `sync_on_commit` on, as rhypedb's own `rhypedb-server` does.
    /// Unlike the server, it builds no vectorizer (see the crate docs).
    pub fn open(data_dir: impl AsRef<Path>) -> CoreResult<Self> {
        let schema = ferropress_schema_sdl::parsed_schema().map_err(AdapterError::from)?;
        // The version-controlled SDL is the authoritative schema, applied at open. rhypedb
        // REFUSES to drop a catalog entry a persisted database still holds unless
        // `allow_schema_shrink` is set (a retirement is one-way and irreversible). We keep that
        // safe default — an accidental SDL field removal must NOT silently drop a live column —
        // and gate the opt-in behind an explicit operator env var: to apply an INTENTIONAL
        // field/type removal to an existing data dir, boot once with
        // `FERROPRESS_ALLOW_SCHEMA_SHRINK=1`. Absent it, the boot fails loudly with rhypedb's
        // dropped-entry list rather than mutating on-disk data.
        let allow_schema_shrink = matches!(
            std::env::var("FERROPRESS_ALLOW_SCHEMA_SHRINK").as_deref(),
            Ok("1") | Ok("true") | Ok("yes")
        );
        // `open_with_options` already returns the `Arc<Database>`; the schema is consumed.
        let db = Database::open_with_options(
            schema,
            data_dir,
            OpenOptions {
                sync_on_commit: true,
                allow_schema_shrink,
                ..Default::default()
            },
        )
        .map_err(AdapterError::from)?;
        Ok(Self::with_db(db))
    }

    /// A database on the same canonical schema that lives only in memory: rhypedb's own
    /// in-memory storage (`Database::open_in_memory`), so every verb, constraint and change
    /// event behaves as on disk, but nothing is written to a file and nothing survives the
    /// handle. It is for short-lived stores such as tests, never a real site.
    ///
    /// The engine starts no background threads in this mode, so cover refreshes it would
    /// queue are left undone (the queue grows with each update, which is why this is for
    /// short-lived stores); rhypedb detects a stale cover and reads through it, so no read is
    /// ever wrong for it.
    pub fn open_in_memory() -> CoreResult<Self> {
        let schema = ferropress_schema_sdl::parsed_schema().map_err(AdapterError::from)?;
        let db =
            Database::open_in_memory(schema, OpenOptions::default()).map_err(AdapterError::from)?;
        Ok(Self::with_db(db))
    }

    fn with_db(db: Arc<Database>) -> Self {
        Self {
            db,
            meta_write_lock: std::sync::Mutex::new(()),
        }
    }

    /// Borrow the raw engine handle. `pub(crate)` so `store_impl`/`convert` can
    /// reach it without exposing rhypedb types beyond this crate.
    pub(crate) fn db(&self) -> &Arc<Database> {
        &self.db
    }

    /// The lock serializing `set_meta`'s read-modify-write (see the field docs).
    pub(crate) fn meta_write_lock(&self) -> &std::sync::Mutex<()> {
        &self.meta_write_lock
    }
}
