//! # ferropress-store-embedded
//!
//! The embedded rhypedb adapter. This is the ONE crate permitted to know rhypedb
//! exists; everything above it speaks the `ferropress-core::RhypeStore` port.
//!
//! Responsibilities:
//!   * Open the embedded engine (`Database::open_with_options`) on the canonical
//!     schema from `ferropress-schema-sdl`.
//!   * Build the `Vectorizer` (every entity has a `search` Vector field) and
//!     start the embed worker, which serves `vector_search` queries. **Known
//!     bug:** nothing enqueues embed jobs, so content written through this
//!     store is never embedded and semantic search does not find it. The
//!     engine enqueues them itself once a vectorizer is attached
//!     (`Database::attach_vectorizer`, rhypedb#69), but this store does not
//!     attach one: with no ONNX runtime loadable, the embed worker deadlocks
//!     re-entrantly inside ort (rhypedb#70), and nothing can yet tell whether a
//!     runtime is loadable without calling into ort. It is fixed separately;
//!     the remote store does embed.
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

use std::path::Path;
use std::sync::Arc;

use rhypedb_engine::database::{Database, OpenOptions};
use rhypedb_engine::vectorizer::{CrossEncoder, Vectorizer, VectorizerConfig};

use ferropress_core::Result as CoreResult;

pub use error::AdapterError;

/// The embedded store handle. Holds the engine `Arc<Database>` and the
/// `Arc<Vectorizer>` (the vectorizer is a SEPARATE object in rhypedb, not owned
/// by `Database`; both wrap the same underlying `Arc<LsmTree>`).
pub struct EmbeddedStore {
    db: Arc<Database>,
    vectorizer: Arc<Vectorizer>,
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
    /// Mirrors the canonical server wiring in rhypedb's own `rhypedb-server`:
    /// open with `sync_on_commit` on, then build the vectorizer from the DB's
    /// catalog id maps and start the embed worker.
    pub fn open(data_dir: impl AsRef<Path>) -> CoreResult<Self> {
        // 1. Parse + validate the canonical schema (parse error -> Core error).
        let schema = ferropress_schema_sdl::parsed_schema().map_err(AdapterError::from)?;

        // 2. Open the embedded engine. Durable commits by default.
        //    `open_with_options` already returns `EngineResult<Arc<Database>>`,
        //    so we assign the `Arc` directly — NOT `Arc::new(...)`. The `schema`
        //    is consumed by value here, so we hand the open a `.clone()` and keep
        //    the original to construct the vectorizer below.
        //
        //    The version-controlled SDL is the authoritative schema, applied at
        //    open. rhypedb REFUSES to drop a catalog entry a persisted database
        //    still holds unless `allow_schema_shrink` is set (a retirement is
        //    one-way and irreversible). We keep that safe default — an accidental
        //    SDL field removal must NOT silently drop a live column — and gate the
        //    opt-in behind an explicit operator env var: to apply an INTENTIONAL
        //    field/type removal to an existing data dir, boot once with
        //    `FERROPRESS_ALLOW_SCHEMA_SHRINK=1`. Absent it, the boot fails loudly
        //    with rhypedb's dropped-entry list rather than mutating on-disk data.
        let allow_schema_shrink = matches!(
            std::env::var("FERROPRESS_ALLOW_SCHEMA_SHRINK").as_deref(),
            Ok("1") | Ok("true") | Ok("yes")
        );
        let db = Database::open_with_options(
            schema.clone(),
            data_dir,
            OpenOptions {
                sync_on_commit: true,
                allow_schema_shrink,
                ..Default::default()
            },
        )
        .map_err(AdapterError::from)?;

        // 3. Build the vectorizer (schema has Vector fields everywhere) and start
        //    the embed worker (schema has @vectorize everywhere). Construct from
        //    the DB's catalog maps, sharing its storage Arc. `Vectorizer::new`
        //    consumes `schema` by value — this is the original (the open got the
        //    clone).
        //
        //    The cross-encoder reranker stays OFF, explicitly: it needs a second
        //    ~280MB model fetched at runtime (the build is offline, ONNX is
        //    dlopen'd) and one forward pass per candidate, and semantic search
        //    ranks by embedding distance alone on every backend (the managed
        //    remote DB runs with it off too). Upstream made Off the default at
        //    7b78190; naming it here keeps the choice ours, not a default's.
        let config = VectorizerConfig {
            cross_encoder: CrossEncoder::Off,
            ..VectorizerConfig::default()
        };
        let vectorizer = Arc::new(
            Vectorizer::with_config(
                Arc::clone(db.storage()),
                schema,
                db.type_ids().clone(),
                db.field_ids().clone(),
                config,
            )
            .map_err(AdapterError::from)?,
        );
        vectorizer.start_worker(1);

        Ok(Self {
            db,
            vectorizer,
            meta_write_lock: std::sync::Mutex::new(()),
        })
    }

    /// Borrow the raw engine handle. `pub(crate)` so `store_impl`/`convert` can
    /// reach it without exposing rhypedb types beyond this crate.
    pub(crate) fn db(&self) -> &Arc<Database> {
        &self.db
    }

    pub(crate) fn vectorizer(&self) -> &Arc<Vectorizer> {
        &self.vectorizer
    }

    /// The lock serializing `set_meta`'s read-modify-write (see the field docs).
    pub(crate) fn meta_write_lock(&self) -> &std::sync::Mutex<()> {
        &self.meta_write_lock
    }
}
