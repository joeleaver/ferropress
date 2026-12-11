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
//! - [`StoredThemes::rebase_draft`] / [`StoredThemes::resolve_conflicts`]: bring the draft
//!   up to date (onto a pending deploy's files, or a chosen file base) and resolve its
//!   conflicts per file ([`draft_rebase`]).
//! - [`StoredThemes::publish`]: run the validation gate
//!   ([`crate::themes::gate::validate`]) on the draft, then commit it as the next revision
//!   and clear it.
//! - [`StoredThemes::commit_revision`]: the guarded "make this tree the next live revision"
//!   step that publish uses, and that reverts and deploys build on.
//! - [`StoredThemes::check_bases`]: the base check at boot ([`boot`]): each file theme's
//!   first boot, its bases (`ThemeBase`) and the newest-base rule, snapshot byte repair,
//!   and a deploy's three-way rebase ([`rebase`], [`merge`]), published when clean (Q1) or
//!   left pending ([`StoredThemes::pending_rebase`]); and the computed
//!   [`StoredThemes::status`].
//! - [`StoredThemes::conflict_sides`]: each conflicted file's base, ours and theirs, with
//!   their bytes, from the draft's open conflicts and the waiting deploy's
//!   ([`conflict_sides`]).
//! - [`StoredThemes::fork`]: copy a revision, or the built-in, into a new store-owned
//!   theme whose r1 records where it came from ([`fork`]); and
//!   [`StoredThemes::lineage`] / [`StoredThemes::descendants`]: the themes it came from
//!   and the themes forked from it, deleted ones included ([`lineage`]).
//! - [`StoredThemes::import`]: a zip archive of a theme folder as a new store-owned theme,
//!   validated, whose revision 1 has source `import` ([`import`]); and
//!   [`StoredThemes::export_zip`]: the export's files form as a zip ([`export_zip`]).
//! - [`StoredThemes::export`]: a tree's changes against its file base, as a git-style
//!   patch and as files, which [`ThemeExport::write_into`] writes into a theme folder whose
//!   tree hash ([`folder_hash`]) is the export's base ([`export`], [`export_folder`]).
//! - Reads: [`StoredThemes::state`], [`StoredThemes::revision`],
//!   [`StoredThemes::list_revisions`], [`StoredThemes::draft`],
//!   [`StoredThemes::read_file`], [`StoredThemes::files_at`].
//! - Serving ([`serving`]): [`StoredThemes::states`], [`StoredThemes::revision_files`] and
//!   [`StoredThemes::record_runtime_failures`], what every instance's live-theme loader
//!   reads and writes (`crate::themes::live`).
//!
//! **Who.** A person's change (a draft write or discard, a publish) takes a
//! [`ThemeEditor`](ferropress_core::theme_editor::ThemeEditor), which exists only for a
//! caller holding `ManageThemes`, so none can be made without that check. Each such change
//! stages its `ThemeChange` audit row, and the author link of the revision it makes, into
//! its own transaction (`ferropress_core::theme_audit`): it is stored with its record or
//! not at all. Changes the system makes (a deploy's revision) name no author. Reads take
//! no editor: serving the live revision needs them too, so the routes and tools that show
//! drafts and history to a person check `ManageThemes` themselves.

mod active;
mod bases;
mod binary_patch;
mod blobs;
mod boot;
mod commit;
mod conflict_sides;
mod delete;
mod diff;
mod draft;
mod draft_rebase;
mod error;
mod export;
mod export_folder;
mod export_zip;
mod fork;
mod fork_manifest;
mod import;
mod limits;
mod line_merge;
mod lineage;
mod markers;
mod merge;
mod publish;
mod read;
mod rebase;
mod records;
mod reset;
mod resolutions;
mod revert;
mod revisions;
mod serving;
mod signature;
mod status;
mod store_owned;
mod tree;

#[cfg(test)]
pub(in crate::themes) mod tests;

use std::sync::Arc;

use ferropress_core::ports::BlobStore;
use ferropress_core::store::RhypeStore;

pub use self::active::ACTIVE_THEME_KEY;
pub use self::blobs::{OBJECTS_PREFIX, blob_key};
#[cfg(test)]
pub(crate) use self::boot::scan_folders_within;
pub use self::boot::{BootAction, BootReport, FailedFolder, FolderScan, FolderTheme, scan_folders};
pub use self::conflict_sides::{ConflictOrigin, ConflictSides};
pub use self::diff::{FileDiff, FileDiffBody, FileStatus, Side, ThemeDiff, unified_patch};
pub use self::draft::FileChange;
pub use self::draft_rebase::{DraftRebased, RebaseTarget};
pub use self::error::{Result, StoredThemeError};
pub use self::export::{ExportedFile, ThemeExport};
pub use self::export_folder::{FolderExportError, WrittenInto, folder_hash};
pub use self::export_zip::{ZipExport, ZipScope};
pub use self::fork::{ForkRequest, ForkSource, Forked, MAX_THEME_NAME_CHARS};
pub use self::import::Imported;
pub use self::limits::MAX_FILES_PER_WRITE;
pub use self::line_merge::{LineMerge, OURS_LABEL, THEIRS_LABEL, merge_lines};
pub use self::lineage::{Ancestor, Descendant, ForkedFrom, Lineage};
pub use self::merge::{ConflictSource, FileConflict, Merge, older_versions, three_way};
pub use self::publish::Published;
pub use self::read::{At, FileAt, RevisionQuery};
pub use self::rebase::{PendingRebase, RebaseOutcome, RebaseProblem};
pub use self::records::{
    BASE_TYPE, DRAFT_TYPE, Draft, DraftRevert, OBJECT_TYPE, ObjectRef, Origin, REVISION_TYPE,
    RevertMode, Revision, STATE_TYPE, Source, ThemeBase, ThemeState, revision_key,
};
pub use self::resolutions::{Choice, ConflictResolution, Resolution};
pub use self::revert::{RevertRequest, Reverted};
pub use self::revisions::{NewLineage, RevisionMeta, StateChange};
pub use self::serving::{RuntimeFailures, StateScan, TreeReadError};
pub use self::status::{LineageStatus, LocalFiles, LocalThemes, LocalThemesHandle, ThemeStatus};
pub use self::store_owned::check_new_theme_id;
pub use self::tree::{Changes, Tree, TreeEntry, sha256_hex};

/// The stored-theme service: records in the store, bytes in the blob store.
#[derive(Clone)]
pub struct StoredThemes {
    store: Arc<dyn RhypeStore>,
    blobs: Arc<dyn BlobStore>,
}

impl StoredThemes {
    pub fn new(store: Arc<dyn RhypeStore>, blobs: Arc<dyn BlobStore>) -> Self {
        Self { store, blobs }
    }
}

/// Now, as epoch milliseconds (UTC), the store's `DateTime`.
pub(crate) fn now_ms() -> i64 {
    let nanos = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    i64::try_from(nanos / 1_000_000).expect("the current time fits in i64 milliseconds")
}
