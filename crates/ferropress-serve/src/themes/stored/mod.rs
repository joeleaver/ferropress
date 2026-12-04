//! Stored themes: the records, blobs, draft and publish core of theme editing
//! (`docs/design/theme-editing.md`, sections 2.2, 4.1 and 4.5, and
//! `docs/design/theme-editing-history.md`, section 11).
//!
//! [`StoredThemes`] is the service layer the admin routes, the MCP tools and the CLI build
//! on. It holds:
//!
//! - **Records** in rhypedb: each theme's lineage head ([`ThemeState`]), its numbered,
//!   immutable [`Revision`]s, its one [`Draft`], and a reference count per blob
//!   ([`ObjectRef`]).
//! - **Bytes** in the `BlobStore`, content-addressed under `themes/objects/<sha256>`, so a
//!   revision that changes one stylesheet costs one blob ([`blobs`]).
//!
//! Every write is one guarded store transaction ([`commit`]): a draft write is guarded on
//! the draft's `version`; anything that creates a revision is guarded on
//! `ThemeState.rev`, allocates the next number inside that transaction, and creates the
//! revision under its unique `"<theme>/<number>"` key, so revision numbers stay dense
//! under concurrent writers (section 11.3). A loser gets
//! [`StoredThemeError::Conflict`] and nothing is written.
//!
//! The operations:
//! - [`StoredThemes::create_lineage`]: a theme's first revision with its `ThemeState`.
//! - [`StoredThemes::write_files`] / [`StoredThemes::discard_draft`]: the draft.
//! - [`StoredThemes::publish`]: validate the draft through the [`ValidationGate`] seam, then
//!   commit it as the next revision and clear it.
//! - [`StoredThemes::commit_revision`]: the guarded "make this tree the next live revision"
//!   step that publish uses, and that reverts and deploys build on.
//! - Reads: [`StoredThemes::state`], [`StoredThemes::revision`],
//!   [`StoredThemes::list_revisions`], [`StoredThemes::draft`],
//!   [`StoredThemes::read_file`], [`StoredThemes::files_at`].

mod blobs;
mod commit;
mod draft;
mod error;
mod gate;
mod limits;
mod publish;
mod read;
mod records;
mod revisions;
mod tree;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use ferropress_core::ports::BlobStore;
use ferropress_core::store::RhypeStore;

pub use self::blobs::{OBJECTS_PREFIX, blob_key};
pub use self::draft::FileChange;
pub use self::error::{Result, StoredThemeError};
pub use self::gate::{GateInput, GateOccasion, GateReport, Problem, Severity, ValidationGate};
pub use self::limits::{
    MAX_FILES_PER_WRITE, MAX_TEXT_FILE_BYTES, STORED_ASSET_EXTENSIONS, TEXT_ASSET_EXTENSIONS,
};
pub use self::publish::Published;
pub use self::read::{At, FileAt, RevisionQuery};
pub use self::records::{
    Actor, Channel, DRAFT_TYPE, Draft, DraftRevert, OBJECT_TYPE, ObjectRef, Origin, REVISION_TYPE,
    RevertMode, Revision, STATE_TYPE, Source, ThemeState, revision_key,
};
pub use self::revisions::{NewLineage, RevisionMeta, StateChange};
pub use self::tree::{Changes, Tree, TreeEntry, sha256_hex};

/// The stored-theme service: records in the store, bytes in the blob store, and the
/// validation gate publish runs.
#[derive(Clone)]
pub struct StoredThemes {
    store: Arc<dyn RhypeStore>,
    blobs: Arc<dyn BlobStore>,
    gate: Arc<dyn ValidationGate>,
}

impl StoredThemes {
    pub fn new(
        store: Arc<dyn RhypeStore>,
        blobs: Arc<dyn BlobStore>,
        gate: Arc<dyn ValidationGate>,
    ) -> Self {
        Self { store, blobs, gate }
    }
}

/// Now, as epoch milliseconds (UTC), the store's `DateTime`.
fn now_ms() -> i64 {
    let nanos = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    i64::try_from(nanos / 1_000_000).expect("the current time fits in i64 milliseconds")
}
