//! The theme-editing wire shapes (`docs/design/theme-editing-surface.md`, section 7.2): what
//! the routes and the MCP tools take and answer, one shape for both.

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use ferropress_serve::themes::gate::Issue;

pub use super::wire_delete::{DeletedThemeDto, DeletedThemeList};
pub use super::wire_lineage::{AncestorDto, DescendantDto, ForkTheme, ForkedDto, LineageDto};

// ---------------------------------------------------------------------------------------
// Answers
// ---------------------------------------------------------------------------------------

/// One theme in `list_themes`.
#[derive(Debug, Clone, Serialize)]
pub struct ThemeSummary {
    pub id: String,
    pub name: String,
    /// `"built_in"`, `"files"` or `"store"`.
    pub kind: &'static str,
    /// Whether it is the theme the site renders.
    pub active: bool,
    /// Whether the live tree differs from its file base (a file theme with live edits).
    pub customized: bool,
    /// The live revision's number; `None` for a theme with no stored lineage (the built-in).
    pub live_revision: Option<u64>,
    /// The highest revision number.
    pub head: Option<u64>,
    /// For a fork, the theme it was forked from (P3).
    pub forked_from: Option<String>,
    /// Where a file theme's lineage stands against its files; `None` for the built-in and
    /// for a store-owned theme.
    pub base: Option<BaseSummary>,
    /// A deploy's rebase waiting for a person.
    pub pending_rebase: Option<PendingSummary>,
    pub draft: Option<DraftSummary>,
    /// The live revision's runtime failures (section 4.4), as the instances report them:
    /// `{revision, fallback, count, last: {path, error, at}}`, or `None`.
    pub runtime_failures: Option<JsonValue>,
    /// What the answering instance serves for the theme, when it has a stored lineage this
    /// instance has loaded; `None` for the built-in.
    pub this_server: Option<ThisServerSummary>,
}

/// What the answering instance serves for a theme with a stored lineage (section 4.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThisServerSummary {
    /// The live revision this instance last loaded; behind `live_revision` only for the
    /// moment a change takes to reach it.
    pub live: u64,
    /// The revision it serves: `live`, an earlier one when `live` does not load, or `None`
    /// when no stored revision loads (a file theme's folder serves; a store-owned theme is
    /// not served).
    pub served: Option<u64>,
    /// The revision a page the live templates fail to render falls back to.
    pub fallback: Option<u64>,
    /// Why the live revision served has no fallback though it has a parent: that parent
    /// does not load, so such a page gets the error page.
    pub fallback_error: Option<String>,
    /// Why `live` is not served, when it is not.
    pub load_error: Option<String>,
    /// What this instance waits for and tries again, while it keeps serving what it serves:
    /// a live revision whose bytes are not stored yet or that the server failed to check, or
    /// the fallback of the live revision it serves.
    pub waiting: Option<String>,
}

impl From<ferropress_serve::themes::live::LiveStatus> for ThisServerSummary {
    fn from(status: ferropress_serve::themes::live::LiveStatus) -> Self {
        Self {
            live: status.live,
            served: status.served,
            fallback: status.fallback,
            fallback_error: status.fallback_error,
            load_error: status.load_error,
            waiting: status.waiting,
        }
    }
}

/// A file theme's base status.
#[derive(Debug, Clone, Serialize)]
pub struct BaseSummary {
    /// The file base the live revision sits on.
    pub hash: String,
    /// The newest file base the site has seen.
    pub newest: String,
    /// `"current"`, `"behind"` or `"conflict"`.
    pub status: &'static str,
    /// What the answering instance's own folder for the theme is: `"newest"`, `"older"`,
    /// `"missing"` or `"fails_to_load"`.
    pub this_server: &'static str,
    /// The base hash of the answering instance's folder, when it loads: what
    /// `rebase_theme`'s `onto_disk_base` names.
    pub this_server_base: Option<String>,
    /// Why the answering instance's folder does not load, for `"fails_to_load"`.
    pub this_server_error: Option<String>,
}

/// A pending deploy rebase, in brief.
#[derive(Debug, Clone, Serialize)]
pub struct PendingSummary {
    /// The base waiting to be rebased onto.
    pub onto: String,
    /// The conflicted paths.
    pub conflicts: Vec<String>,
    /// The paths the deploy takes back to an earlier base's version, to check.
    pub older_versions: Vec<String>,
}

/// A theme's draft, in brief.
#[derive(Debug, Clone, Serialize)]
pub struct DraftSummary {
    pub version: u64,
    /// The live revision it started from.
    pub from_revision: u64,
    /// The file base its tree sits on: a waiting deploy's `onto` once the draft is
    /// rebased onto it, so a client can tell whether the deploy's files are in the draft.
    pub base: String,
    /// The paths whose content differs from the live revision's.
    pub changed_paths: Vec<String>,
    /// The paths still to resolve.
    pub conflicts: Vec<String>,
    /// An older file base a person chose (section 3.4, step 5).
    pub chosen_base: Option<String>,
    /// A revert brought into the draft, which its publish records.
    pub revert: Option<DraftRevertDto>,
}

/// A revert recorded on a draft.
#[derive(Debug, Clone, Serialize)]
pub struct DraftRevertDto {
    pub to: u64,
    pub mode: &'static str,
}

/// One file in `list_theme_files`.
#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// `"manifest"`, `"template"` or `"asset"`.
    pub kind: &'static str,
    /// Against the file base the listed tree sits on: `"unchanged"`, `"modified"`,
    /// `"added"`, `"deleted"` (listed with the base's size and hash) or `"conflict"` (a
    /// draft path still to resolve).
    pub status: &'static str,
}

/// The files of a theme, as of one state.
#[derive(Debug, Clone, Serialize)]
pub struct FileList {
    pub files: Vec<FileEntry>,
}

/// One file's content (`read_theme_file`). Always JSON, never the file's own type, so a
/// draft SVG or script never runs under `/admin`.
#[derive(Debug, Clone, Serialize)]
pub struct FileContent {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    /// `"utf8"` (the content as is) or `"base64"`.
    pub encoding: &'static str,
    pub content: String,
}

/// What a draft write answers.
#[derive(Debug, Clone, Serialize)]
pub struct DraftWritten {
    pub draft_version: u64,
    /// Whether the draft, as written, loads ([`ferropress_serve::themes::gate::quick_check`]).
    pub quick_check: QuickCheck,
}

/// A draft write's quick check: the full gate runs on validate and publish.
#[derive(Debug, Clone, Serialize)]
pub struct QuickCheck {
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

/// A draft's new version.
#[derive(Debug, Clone, Serialize)]
pub struct DraftVersion {
    pub draft_version: u64,
}

/// Nothing to answer (a discarded draft).
#[derive(Debug, Clone, Serialize)]
pub struct Empty {}

/// The gate's verdict (`validate_theme`).
#[derive(Debug, Clone, Serialize)]
pub struct Validation {
    /// Whether it may be published: no error.
    pub ok: bool,
    /// Every error and warning, in the gate's step order.
    pub problems: Vec<Issue>,
    /// The site pages the gate rendered (step 7), as root-relative URLs.
    pub pages_rendered: Vec<String>,
}

/// One previewed page (`preview_theme`): the status a visitor would get (200, 404 with the
/// theme's not-found page, or 500), the document when one rendered (`None` on a 500), and
/// the problems found on it: a render failure at its file and line, an output warning, the
/// tree's stylesheet warnings, or the load error of a tree that does not load.
#[derive(Debug, Clone, Serialize)]
pub struct PreviewDto {
    pub status: u16,
    pub html: Option<String>,
    pub problems: Vec<Issue>,
}

/// One revision (`Rev`).
#[derive(Debug, Clone, Serialize)]
pub struct Rev {
    pub number: u64,
    /// The revision live when it was made; 0 for r1.
    pub parent: u64,
    /// `"deploy"`, `"admin"`, `"mcp"`, `"cli"`, `"revert"`, `"fork"` or `"import"`.
    pub source: &'static str,
    pub message: String,
    /// The author's name as it was then; `None` for the system (a deploy).
    pub author: Option<String>,
    /// The token it was made with; `None` for a session or the system.
    pub via_token: Option<TokenDto>,
    /// Epoch milliseconds, UTC.
    pub created_at: i64,
    /// The file base it sits on; `""` for a store-owned theme.
    pub base_hash: String,
    pub tree_hash: String,
    /// What it changed against its parent.
    pub changes: ChangesDto,
    /// For a revert, the revision reverted to.
    pub reverted_to: Option<u64>,
    /// For a revert, `"exact"` or `"edits_only"`.
    pub revert_mode: Option<&'static str>,
    /// For a deploy: `{base_hash, first_boot_at, merged}`.
    pub deploy: Option<JsonValue>,
    /// For r1 of a fork: `{theme_id, name, number, tree_hash, ferropress_version}`.
    pub forked_from: Option<JsonValue>,
}

/// A token as history names it.
#[derive(Debug, Clone, Serialize)]
pub struct TokenDto {
    pub id: u64,
    /// The token's public hint (`fpat_k3J9…`).
    pub hint: String,
    /// The token's name, while it exists (a revoked token's is gone).
    pub name: Option<String>,
}

/// Paths a revision added, modified and deleted.
#[derive(Debug, Clone, Serialize)]
pub struct ChangesDto {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
}

/// A revision just made by a publish or a revert, with the gate's warnings (which did not
/// block it, and are shown).
#[derive(Debug, Clone, Serialize)]
pub struct PublishedRev {
    #[serde(flatten)]
    pub rev: Rev,
    pub warnings: Vec<Issue>,
}

/// A page of the timeline (`list_theme_revisions`).
#[derive(Debug, Clone, Serialize)]
pub struct RevisionPage {
    pub theme: TimelineTheme,
    /// A deploy whose rebase waits, shown above the newest revision.
    pub pending_deploy: Option<PendingDeploy>,
    /// Newest first.
    pub revisions: Vec<Rev>,
}

/// The theme a timeline is of.
#[derive(Debug, Clone, Serialize)]
pub struct TimelineTheme {
    pub id: String,
    pub name: String,
    pub live: u64,
    pub head: u64,
    /// When the theme was deleted (epoch milliseconds), or `None` while it isn't: a
    /// deleted theme's history stays readable, and a reader shows it read-only.
    pub deleted_at: Option<i64>,
}

/// A deploy waiting for its rebase.
#[derive(Debug, Clone, Serialize)]
pub struct PendingDeploy {
    pub onto: String,
    pub conflicts: Vec<String>,
}

/// One revision with its files and audit rows (`get_theme_revision`).
#[derive(Debug, Clone, Serialize)]
pub struct RevisionDetail {
    #[serde(flatten)]
    pub rev: Rev,
    pub files: Vec<RevisionFile>,
    /// The audit rows tied to it: its own publish or revert, and the draft changes it
    /// published, oldest first.
    pub audit: Vec<AuditEntry>,
}

/// One file of a revision.
#[derive(Debug, Clone, Serialize)]
pub struct RevisionFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// One audit row.
#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    /// The author's name as it was then.
    pub author: String,
    pub via_token: Option<TokenDto>,
    /// `write`, `delete`, `reset`, `discard`, `rebase`, `resolve`, `publish`, `revert`, …;
    /// `None` for one a newer build wrote.
    pub action: Option<&'static str>,
    pub paths: Vec<String>,
    /// Epoch milliseconds, UTC.
    pub at: i64,
}

/// A diff between two states (`diff_theme`).
#[derive(Debug, Clone, Serialize)]
pub struct DiffDto {
    pub files: Vec<FileDiffDto>,
}

/// One changed path: a patch for a text file, sizes and hashes otherwise.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum FileDiffDto {
    Text {
        path: String,
        /// `"added"`, `"modified"` or `"deleted"`.
        status: &'static str,
        /// A git-style unified diff.
        patch: String,
    },
    Binary {
        path: String,
        status: &'static str,
        binary: BinaryDiff,
    },
}

/// A non-text file's two sides.
#[derive(Debug, Clone, Serialize)]
pub struct BinaryDiff {
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
    pub old_sha256: Option<String>,
    pub new_sha256: Option<String>,
}

/// One conflicted file: each side's SHA-256, `None` where the file is absent.
#[derive(Debug, Clone, Serialize)]
pub struct ConflictDto {
    pub path: String,
    pub base_sha256: Option<String>,
    pub ours_sha256: Option<String>,
    pub theirs_sha256: Option<String>,
}

/// Each conflicted file's three versions (`get_theme_conflicts`).
#[derive(Debug, Clone, Serialize)]
pub struct ConflictFilesDto {
    pub files: Vec<ConflictFileDto>,
}

/// One conflicted file: its base, ours and theirs, each `None` where that side lacks it.
#[derive(Debug, Clone, Serialize)]
pub struct ConflictFileDto {
    pub path: String,
    /// `"draft"`: held in the draft (open, or resolved there: see `resolved`), ours being
    /// the draft's version when it was rebased. `"deploy"`: the waiting deploy's conflict
    /// with live that the draft does not hold (not brought in yet), ours being live's.
    pub origin: &'static str,
    pub base: Option<FileContent>,
    pub ours: Option<FileContent>,
    pub theirs: Option<FileContent>,
    /// How the draft resolved it: `"ours"`, `"theirs"`, or `"edited"` (a file written that
    /// is neither side); `None` while it is open. A resolved one can be resolved again.
    pub resolved: Option<&'static str>,
    /// The proposed line-level merge of ours and theirs from the base; `None` for a binary
    /// file, a side that lacks the file, or text that is not UTF-8.
    pub merged: Option<MergedDto>,
}

/// A proposed three-way merge of a conflicted text file.
#[derive(Debug, Clone, Serialize)]
pub struct MergedDto {
    /// The merged text. Where both sides changed the same lines it holds git-style markers:
    /// a `<<<<<<< ours` line, our lines, `=======`, their lines, `>>>>>>> theirs`.
    pub content: String,
    /// How many marked conflicts `content` holds; 0 is a clean merge, to write as it is.
    pub conflicts: usize,
}

/// How a revert ended: published (a `Rev`), or put into the draft.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum RevertDto {
    Published(Box<PublishedRev>),
    IntoDraft {
        draft_version: u64,
        conflicts: Vec<ConflictDto>,
    },
}

/// The draft after a rebase (`rebase_theme`).
#[derive(Debug, Clone, Serialize)]
pub struct RebaseDto {
    pub draft_version: u64,
    /// The paths whose version the rebase changed in the draft.
    pub merged: Vec<String>,
    pub conflicts: Vec<ConflictDto>,
    /// The paths taken back to an earlier base's version, to check.
    pub older_versions: Vec<String>,
    /// The base hash of this instance's files the draft was rebased onto: the one asked for,
    /// or, with none asked for, this instance's older files (`base.this_server` "older").
    /// `null` when the draft was rebased onto the live revision.
    pub onto_disk_base: Option<String>,
}

/// The draft after resolving conflicts.
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedDto {
    pub draft_version: u64,
    /// The paths still to resolve.
    pub conflicts: Vec<String>,
}

/// A state's changes against its file base, for git (`export_theme_changes`, and the admin's
/// patch download; section 8.1).
#[derive(Debug, Clone, Serialize)]
pub struct ExportDto {
    pub theme: String,
    /// What was exported: `"live"`, `"draft"` or `"revision"`.
    pub from: &'static str,
    /// The revision exported (the live revision's number for `live`); `None` for the draft.
    pub revision: Option<u64>,
    /// The tree hash of the folder the export applies to: a file theme's recorded base, or
    /// the empty tree's hash for a store-owned theme. Compare it with `ferropress-server
    /// theme base-hash <dir>` before applying.
    pub base_hash: String,
    /// The tree hash of the exported tree: the folder's hash once the export is applied.
    pub tree_hash: String,
    /// The git-style patch, paths relative to the theme folder (`git apply` in the folder,
    /// or `git apply --directory=themes/<id>` from the repo root). A binary file (an image, a
    /// font, or bytes that are not UTF-8) is in it whole, as a git binary patch.
    pub patch: String,
    /// Every changed path, in path order.
    pub files: Vec<ExportedFileDto>,
}

/// A zip export (`export_theme_changes` with `format: "zip"`): the archive base64, and what
/// it holds. The admin route serves the archive itself.
#[derive(Debug, Clone, Serialize)]
pub struct ZipExportDto {
    pub theme: String,
    /// What was exported: `"live"`, `"draft"` or `"revision"`.
    pub from: &'static str,
    /// The revision exported (the live revision's number for `live`); `None` for the draft.
    pub revision: Option<u64>,
    /// `"changes"` (the files changed against the base) or `"theme"` (every file).
    pub scope: &'static str,
    /// As for the patch: the tree hash of the folder a changes archive applies to.
    pub base_hash: String,
    pub tree_hash: String,
    /// The archive's files, relative to the theme folder (each sits under `<theme>/` in
    /// the archive), in path order.
    pub paths: Vec<String>,
    /// The paths deleted against the base, which a zip cannot carry (scope `changes`).
    pub deleted: Vec<String>,
    pub zip_base64: String,
}

/// A theme imported from a zip archive (`import_theme`): the new store-owned theme, its
/// revision 1 (source `import`), and the gate's warnings.
#[derive(Debug, Clone, Serialize)]
pub struct ImportedDto {
    pub id: String,
    pub name: String,
    pub revision: Rev,
    pub warnings: Vec<Issue>,
    /// The archive's top folder that held the theme, when it was nested in one.
    pub folder: Option<String>,
    /// The archive's files that are not part of a theme tree (a README, `__MACOSX/`…),
    /// ignored as the folder loader ignores them.
    pub ignored: Vec<String>,
}

/// One changed path of an export, with a text file's content in the exported tree.
///
/// A binary file carries no content here: the patch already holds it whole, as a git
/// binary patch, and sending it again base64 would double the answer for the files that
/// make it large. Its bytes, base64, are `read_theme_file` with the export's `from`.
#[derive(Debug, Clone, Serialize)]
pub struct ExportedFileDto {
    pub path: String,
    /// `"added"`, `"modified"` or `"deleted"`.
    pub status: &'static str,
    /// Whether the file is binary (an image, a font, or bytes that are not UTF-8 on some
    /// side), so it is in the patch as a git binary patch and has no `content` here.
    pub binary: bool,
    /// The file's size in bytes in the exported tree; `None` for a deleted file.
    pub size: Option<u64>,
    /// `"utf8"` for a text file's content; `None` for a binary or a deleted file.
    pub encoding: Option<&'static str>,
    /// A text file's content; `None` for a binary or a deleted file.
    pub content: Option<String>,
}

// ---------------------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------------------

/// A draft write (`write_theme_files`).
#[derive(Debug, Clone, Deserialize)]
pub struct WriteFiles {
    /// The draft's current version; 0 starts a draft.
    pub draft_version: u64,
    pub files: Vec<FileWrite>,
}

/// One file of a draft write: exactly one of `content` (UTF-8 text), `content_base64`, or
/// `delete: true`.
#[derive(Debug, Clone, Deserialize)]
pub struct FileWrite {
    pub path: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub content_base64: Option<String>,
    #[serde(default)]
    pub delete: bool,
}

/// A reset (`reset_theme_files`): `paths` absent resets every file.
#[derive(Debug, Clone, Deserialize)]
pub struct ResetFiles {
    pub draft_version: u64,
    #[serde(default)]
    pub paths: Option<Vec<String>>,
}

/// A publish (`publish_theme`).
#[derive(Debug, Clone, Deserialize)]
pub struct PublishDraft {
    pub draft_version: u64,
    #[serde(default)]
    pub message: String,
}

/// A revert (`revert_theme`).
#[derive(Debug, Clone, Deserialize)]
pub struct RevertTo {
    /// The revision to revert to.
    pub to: u64,
    /// `"edits_only"` or `"exact"`: required when that revision's file base is not the
    /// newest.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub into_draft: bool,
}

/// A rebase (`rebase_theme`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RebaseDraft {
    /// The base hash of this instance's files the caller saw (`this_server_base`): rebase
    /// onto them (section 3.4, step 5) instead of the live revision.
    #[serde(default)]
    pub onto_disk_base: Option<String>,
    /// Rebase onto the live revision (and a waiting deploy's files), whatever this
    /// instance's files are. Without either field the service picks the target from the
    /// theme's state; giving both is refused.
    #[serde(default)]
    pub onto_live: bool,
}

/// Conflict resolutions for the draft.
#[derive(Debug, Clone, Deserialize)]
pub struct ResolveConflicts {
    pub draft_version: u64,
    pub resolutions: Vec<ResolutionDto>,
}

/// One conflicted path's resolution: `keep` is `"ours"` or `"theirs"`.
#[derive(Debug, Clone, Deserialize)]
pub struct ResolutionDto {
    pub path: String,
    pub keep: String,
}
