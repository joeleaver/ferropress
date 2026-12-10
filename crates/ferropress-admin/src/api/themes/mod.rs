//! Theme editing (`docs/design/theme-editing-surface.md`, section 7.1): the wire shapes of
//! the `/admin/api/themes` routes, mirroring `ferropress-http/src/admin/themes/wire.rs`,
//! and the calls that reach them.
//!
//! - [`paths`] builds every route's path and query (pure, unit-tested).
//! - [`error`] reads a refusal: the status says the kind, the body
//!   `{error, field?, problems?}` says the rest.
//! - [`calls`] sends the requests.
//! - [`lineage`] holds the fork and lineage shapes (P3).
//! - [`deleted`] holds the deleted themes' shape (P3).
//!
//! serde ignores fields the admin does not read, so a newer server's additions never
//! break an older admin.

use std::rc::Rc;

use serde::{Deserialize, Serialize};

mod calls;
mod deleted;
mod error;
mod lineage;
mod paths;

pub use calls::*;
pub use deleted::DeletedTheme;
pub(crate) use deleted::DeletedThemeList;
pub use error::{ThemeError, ThemeErrorKind};
pub use lineage::*;
pub use paths::*;

// ── Answers ─────────────────────────────────────────────────────────────────────────

/// One theme in the list.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThemeSummary {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `"built_in"`, `"files"` or `"store"`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub customized: bool,
    #[serde(default)]
    pub live_revision: Option<u64>,
    #[serde(default)]
    pub head: Option<u64>,
    #[serde(default)]
    pub forked_from: Option<String>,
    #[serde(default)]
    pub base: Option<BaseSummary>,
    #[serde(default)]
    pub pending_rebase: Option<PendingSummary>,
    #[serde(default)]
    pub draft: Option<DraftSummary>,
    /// `{revision, fallback, count, last: {path, error, at}}`.
    #[serde(default)]
    pub runtime_failures: Option<RuntimeFailures>,
}

impl ThemeSummary {
    /// Whether the theme is kept only in the site's store (a fork or a zip import), with no
    /// files on the server to compare it with.
    pub fn store_owned(&self) -> bool {
        self.kind == "store"
    }

    /// Whether a deploy is waiting and the draft doesn't hold its files yet: no
    /// draft, or one still on the older files. A draft that has been rebased onto
    /// the deploy, or one whose files a person chose, holds them, and publishing
    /// it ends the wait.
    pub fn deploy_outside_draft(&self) -> bool {
        let Some(pending) = &self.pending_rebase else {
            return false;
        };
        !self
            .draft
            .as_ref()
            .is_some_and(|d| d.chosen_base.is_some() || d.base == pending.onto)
    }
}

/// A file theme's base status.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct BaseSummary {
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub newest: String,
    /// `"current"`, `"behind"` or `"conflict"`.
    #[serde(default)]
    pub status: String,
    /// `"newest"`, `"older"`, `"missing"` or `"fails_to_load"`.
    #[serde(default)]
    pub this_server: String,
    #[serde(default)]
    pub this_server_base: Option<String>,
    #[serde(default)]
    pub this_server_error: Option<String>,
}

/// A deploy's rebase, waiting for a person.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct PendingSummary {
    #[serde(default)]
    pub onto: String,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub older_versions: Vec<String>,
}

/// A theme's draft, in brief.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DraftSummary {
    pub version: u64,
    #[serde(default)]
    pub from_revision: u64,
    /// The file base the draft sits on: a waiting deploy's `onto` once the draft
    /// has been rebased onto it.
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub changed_paths: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub chosen_base: Option<String>,
    #[serde(default)]
    pub revert: Option<DraftRevert>,
}

/// A revert brought into the draft.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DraftRevert {
    pub to: u64,
    #[serde(default)]
    pub mode: String,
}

/// The live revision's runtime failures, as the instances report them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RuntimeFailures {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub fallback: Option<u64>,
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub last: Option<RuntimeFailure>,
}

/// The newest runtime failure.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RuntimeFailure {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub at: i64,
}

/// One file in a theme's tree.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct FileEntry {
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    /// `"manifest"`, `"template"` or `"asset"`.
    #[serde(default)]
    pub kind: String,
    /// `"unchanged"`, `"modified"`, `"added"`, `"deleted"` or `"conflict"`.
    #[serde(default)]
    pub status: String,
}

#[derive(Deserialize)]
pub(crate) struct FileList {
    pub files: Vec<FileEntry>,
}

#[derive(Deserialize)]
pub(crate) struct ThemeList {
    pub themes: Vec<ThemeSummary>,
}

/// One file's content.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct FileContent {
    pub path: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    /// `"utf8"` or `"base64"`.
    #[serde(default)]
    pub encoding: String,
    #[serde(default)]
    pub content: String,
}

impl FileContent {
    /// Whether the content is text the code editor can show.
    pub fn is_text(&self) -> bool {
        self.encoding == "utf8"
    }

    /// The draft write that puts this content back at `path` byte for byte: text as text, an
    /// image or a font as the base64 it was read as.
    pub fn write_back(self, path: impl Into<String>) -> FileWrite {
        if self.is_text() {
            FileWrite::text(path, self.content)
        } else {
            FileWrite::base64(path, self.content)
        }
    }
}

/// One problem the validation gate (or a draft write's quick check) found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Issue {
    /// `"error"` or `"warning"`.
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub check: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub line: Option<usize>,
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub message: String,
}

impl Issue {
    pub fn is_error(&self) -> bool {
        self.severity == "error"
    }
}

/// What a draft write answers.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DraftWritten {
    pub draft_version: u64,
    #[serde(default)]
    pub quick_check: QuickCheck,
}

/// A draft write's quick check.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct QuickCheck {
    #[serde(default)]
    pub errors: Vec<Issue>,
    #[serde(default)]
    pub warnings: Vec<Issue>,
}

/// A draft's new version.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DraftVersion {
    pub draft_version: u64,
}

/// The gate's verdict.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Validation {
    pub ok: bool,
    #[serde(default)]
    pub problems: Vec<Issue>,
    #[serde(default)]
    pub pages_rendered: Vec<String>,
}

/// One revision.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Rev {
    pub number: u64,
    #[serde(default)]
    pub parent: u64,
    /// `"deploy"`, `"admin"`, `"mcp"`, `"cli"`, `"revert"`, `"fork"` or `"import"`.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub via_token: Option<TokenRef>,
    /// Epoch milliseconds.
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub base_hash: String,
    #[serde(default)]
    pub tree_hash: String,
    #[serde(default)]
    pub changes: Changes,
    #[serde(default)]
    pub reverted_to: Option<u64>,
    /// `"exact"` or `"edits_only"`.
    #[serde(default)]
    pub revert_mode: Option<String>,
    /// `{base_hash, first_boot_at, merged}`.
    #[serde(default)]
    pub deploy: Option<DeployInfo>,
    /// For revision 1 of a fork, where it came from.
    #[serde(default)]
    pub forked_from: Option<ForkedFrom>,
}

/// A deploy revision's facts.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DeployInfo {
    #[serde(default)]
    pub base_hash: String,
    #[serde(default)]
    pub first_boot_at: Option<i64>,
    #[serde(default)]
    pub merged: bool,
}

/// A token as history names it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct TokenRef {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// Paths a revision added, modified and deleted.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Changes {
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub modified: Vec<String>,
    #[serde(default)]
    pub deleted: Vec<String>,
}

impl Changes {
    /// Every changed path with its status (`"added"`, `"modified"`, `"deleted"`), in
    /// path order.
    pub fn entries(&self) -> Vec<(String, &'static str)> {
        let mut out: Vec<(String, &'static str)> = self
            .added
            .iter()
            .map(|p| (p.clone(), "added"))
            .chain(self.modified.iter().map(|p| (p.clone(), "modified")))
            .chain(self.deleted.iter().map(|p| (p.clone(), "deleted")))
            .collect();
        out.sort();
        out
    }
}

/// A revision just made by a publish or revert, with the gate's warnings.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct PublishedRev {
    #[serde(flatten)]
    pub rev: Rev,
    #[serde(default)]
    pub warnings: Vec<Issue>,
}

/// A theme just imported from a zip (`POST /admin/api/themes/import`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ImportedTheme {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Its revision 1, source `import`.
    pub revision: Rev,
    /// The gate's warnings (an import with errors is refused).
    #[serde(default)]
    pub warnings: Vec<Issue>,
    /// The archive's top-level folder the theme was in, if it was in one.
    #[serde(default)]
    pub folder: Option<String>,
    /// Paths in the archive that are no part of a theme, left out.
    #[serde(default)]
    pub ignored: Vec<String>,
}

/// A page of the timeline.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RevisionPage {
    pub theme: TimelineTheme,
    #[serde(default)]
    pub pending_deploy: Option<PendingDeploy>,
    #[serde(default)]
    pub revisions: Vec<Rev>,
}

/// The theme a timeline is of.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct TimelineTheme {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub live: u64,
    #[serde(default)]
    pub head: u64,
    /// When the theme was deleted (epoch milliseconds), or `None` while it isn't:
    /// a deleted theme's history is shown read-only.
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

/// A deploy waiting for its rebase.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct PendingDeploy {
    #[serde(default)]
    pub onto: String,
    #[serde(default)]
    pub conflicts: Vec<String>,
}

/// One revision with its files.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RevisionDetail {
    #[serde(flatten)]
    pub rev: Rev,
    #[serde(default)]
    pub files: Vec<RevisionFile>,
}

/// One file of a revision.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RevisionFile {
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
}

/// A diff between two states.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Diff {
    #[serde(default)]
    pub files: Vec<FileDiff>,
}

/// One changed path: a patch for a text file, sizes and hashes otherwise.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct FileDiff {
    pub path: String,
    /// `"added"`, `"modified"` or `"deleted"`.
    #[serde(default)]
    pub status: String,
    /// A git-style unified diff, for a text file.
    #[serde(default)]
    pub patch: Option<String>,
    /// The two sides of a non-text file.
    #[serde(default)]
    pub binary: Option<BinaryDiff>,
}

/// A non-text file's two sides.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct BinaryDiff {
    #[serde(default)]
    pub old_size: Option<u64>,
    #[serde(default)]
    pub new_size: Option<u64>,
    #[serde(default)]
    pub old_sha256: Option<String>,
    #[serde(default)]
    pub new_sha256: Option<String>,
}

/// One conflicted file's sides.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ConflictSides {
    pub path: String,
    #[serde(default)]
    pub base_sha256: Option<String>,
    #[serde(default)]
    pub ours_sha256: Option<String>,
    #[serde(default)]
    pub theirs_sha256: Option<String>,
}

/// `GET …/conflicts`: every conflicted file with its three sides' bytes.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ConflictFiles {
    #[serde(default)]
    pub files: Vec<ConflictFile>,
}

/// One conflicted file: the common ancestor (`base`), the version kept today
/// (`ours`: the draft's for a `"draft"` conflict, live for a `"deploy"` one) and the
/// new files' version (`theirs`). A side that lacks the file is `None`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ConflictFile {
    pub path: String,
    /// `"draft"` (held in the draft, open or resolved there) or `"deploy"`.
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub base: Option<FileContent>,
    #[serde(default)]
    pub ours: Option<FileContent>,
    #[serde(default)]
    pub theirs: Option<FileContent>,
    /// How the draft resolved it: `"ours"`, `"theirs"` or `"edited"`; `None` while
    /// it is open (or for the deploy's). The draft keeps a resolved conflict's sides,
    /// so it can be resolved again.
    #[serde(default)]
    pub resolved: Option<String>,
    /// The server's proposed line merge of ours and theirs; `None` for an image, a
    /// font, or a side that lacks the file.
    #[serde(default)]
    pub merged: Option<MergedProposal>,
}

/// A proposed three-way merge of a conflicted text file.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct MergedProposal {
    /// The merged text, git-style markers around each clash.
    pub content: String,
    /// How many clashes `content` marks; 0 is a clean merge.
    #[serde(default)]
    pub conflicts: usize,
}

/// How a revert ended: published, or put into the draft (untagged on the wire: a
/// published revert carries `number`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum RevertOutcome {
    Published(Box<PublishedRev>),
    IntoDraft {
        draft_version: u64,
        #[serde(default)]
        conflicts: Vec<ConflictSides>,
    },
}

/// The draft after a rebase.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Rebased {
    pub draft_version: u64,
    #[serde(default)]
    pub merged: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<ConflictSides>,
    #[serde(default)]
    pub older_versions: Vec<String>,
}

/// The draft after resolving conflicts.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Resolved {
    pub draft_version: u64,
    #[serde(default)]
    pub conflicts: Vec<String>,
}

// ── Requests ────────────────────────────────────────────────────────────────────────

/// One file of a draft write: text content, an image's or a font's bytes
/// (base64), or a deletion.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileWrite {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Shared, so an image or a font the editor also shows is not copied to be sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<Rc<String>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub delete: bool,
}

impl FileWrite {
    pub fn text(path: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: Some(content.into()),
            content_base64: None,
            delete: false,
        }
    }

    /// Bytes (an image or a font) already base64-encoded.
    pub fn base64(path: impl Into<String>, encoded: impl Into<String>) -> Self {
        Self::base64_shared(path, Rc::new(encoded.into()))
    }

    /// [`base64`](Self::base64), sending base64 the caller keeps too (the editor shows the
    /// image or font it writes) without a copy of it.
    pub fn base64_shared(path: impl Into<String>, encoded: Rc<String>) -> Self {
        Self {
            path: path.into(),
            content: None,
            content_base64: Some(encoded),
            delete: false,
        }
    }

    pub fn delete(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: None,
            content_base64: None,
            delete: true,
        }
    }
}

/// `PUT …/draft`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WriteFiles {
    pub draft_version: u64,
    pub files: Vec<FileWrite>,
}

/// `POST …/draft/reset`: `paths` absent resets every file.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResetFiles {
    pub draft_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

/// `POST …/publish`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PublishDraft {
    pub draft_version: u64,
    pub message: String,
}

/// `POST …/revert`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RevertTo {
    pub to: u64,
    /// `"edits_only"` or `"exact"`; only sent when the revision's base is not the
    /// newest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub into_draft: bool,
}

/// `POST …/rebase`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RebaseDraft {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onto_disk_base: Option<String>,
    /// Rebase onto the live revision (and a waiting deploy's files), whatever this
    /// server's files are: with neither field the server picks from the theme's state.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub onto_live: bool,
}

/// `POST …/draft/resolve`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResolveConflicts {
    pub draft_version: u64,
    pub resolutions: Vec<Resolution>,
}

/// Which side a conflicted path keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    Ours,
    Theirs,
}

/// One conflicted path's resolution.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Resolution {
    pub path: String,
    pub keep: Keep,
}

#[cfg(test)]
mod tests;
