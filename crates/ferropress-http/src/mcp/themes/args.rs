//! The theme-editing tools' arguments, and their conversion into the theme service's request
//! shapes ([`crate::admin::themes::wire`], which carry no JSON Schema, which MCP needs).
//! Values the service checks itself (a state name, a revert `mode`, a resolution's `keep`)
//! stay text here, so a bad one is refused by the service with the `field` it names, as
//! the admin route refuses it. Every tool refuses an argument it does not know, so a misspelt
//! `from` can never fall back to a default state.

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;

use crate::admin::themes::wire;

/// A theme and the state to read.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ThemeFrom {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// Which state: "live", "draft", "base" (the file base the draft sits on if there is a
    /// draft, else the live revision's), or a revision number ("3" or "r3"). See each
    /// tool's description for its default.
    #[serde(default)]
    pub from: Option<String>,
}

/// A theme alone.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ThemeOnly {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
}

/// `read_theme_file` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadFile {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The file's path inside the theme folder, e.g. "base.html" or "assets/site.css".
    pub path: String,
    /// Which state to read it from: "live" (the default), "draft", "base", or a revision
    /// number (the file as of that revision).
    #[serde(default)]
    pub from: Option<String>,
}

/// `preview_theme` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Preview {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The public URL path to render, e.g. "/" (the front page) or "/hello-world".
    pub path: String,
    /// What to render it with: "draft" (the default), "live", or a revision number ("3"
    /// or "r3").
    #[serde(default)]
    pub from: Option<String>,
}

/// `write_theme_files` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct WriteFiles {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The draft's current version (list_themes' `draft.version`, or the last write's
    /// answer); 0 starts a draft from the live revision. A stale version is a conflict.
    pub draft_version: u64,
    /// The files to write or delete, at most 200 per call.
    pub files: Vec<FileWrite>,
}

/// One file of a draft write: exactly one of `content`, `content_base64`, or
/// `delete: true`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FileWrite {
    /// The file's path inside the theme folder.
    pub path: String,
    /// The file's whole new content, as UTF-8 text.
    #[serde(default)]
    pub content: Option<String>,
    /// The file's whole new content, base64-encoded: how an image or a font is written
    /// (png jpg jpeg gif webp avif ico woff woff2 ttf otf, up to 16 MiB each, and it must
    /// be the format its extension names). Text may be sent this way too.
    #[serde(default)]
    pub content_base64: Option<String>,
    /// Delete the file from the draft.
    #[serde(default)]
    pub delete: bool,
}

impl From<WriteFiles> for (String, wire::WriteFiles) {
    fn from(args: WriteFiles) -> Self {
        let files = args
            .files
            .into_iter()
            .map(|f| wire::FileWrite {
                path: f.path,
                content: f.content,
                content_base64: f.content_base64,
                delete: f.delete,
            })
            .collect();
        (
            args.theme,
            wire::WriteFiles {
                draft_version: args.draft_version,
                files,
            },
        )
    }
}

/// A theme and its draft's version.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ThemeDraft {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The draft's current version. A stale version is a conflict.
    pub draft_version: u64,
}

/// `reset_theme_files` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ResetFiles {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The draft's current version; 0 starts a draft and resets in it.
    pub draft_version: u64,
    /// The paths to put back to the base's version (a path the base lacks is deleted from
    /// the draft). Omit it to reset every file.
    #[serde(default)]
    pub paths: Option<Vec<String>>,
}

/// `resolve_theme_conflicts` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ResolveConflicts {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The draft's current version (rebase_theme's answer gives it).
    pub draft_version: u64,
    /// One entry per conflicted path to resolve now; paths you leave out stay conflicted.
    pub resolutions: Vec<Resolution>,
}

/// One conflicted path's resolution.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Resolution {
    /// A path rebase_theme listed in `conflicts`.
    pub path: String,
    /// "ours" keeps the draft's version (the site's live edit); "theirs" takes the
    /// incoming version (the deploy's files, or the newer live revision). To write a
    /// merged version instead, write the file with write_theme_files: a write resolves
    /// the path it writes.
    pub keep: String,
}

/// `publish_theme` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Publish {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The draft's current version. A stale version is a conflict.
    pub draft_version: u64,
    /// What the change is, for the history (like a commit message).
    #[serde(default)]
    pub message: String,
}

/// `list_theme_revisions` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ListRevisions {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// How many revisions, newest first: 1 to 200, default 20.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Only revisions numbered below this one (the next page: the last number you saw).
    #[serde(default)]
    pub before: Option<u64>,
    /// Only revisions of this source: "deploy", "admin", "mcp", "revert", "fork" or
    /// "import".
    #[serde(default)]
    pub source: Option<String>,
}

/// `get_theme_revision` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GetRevision {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The revision's number.
    pub revision: u64,
}

/// `diff_theme` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Diff {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The old side: "live", "draft", "base" (the file base of the other side), a
    /// revision number, or another theme's revision as "<theme>@<number>" (or
    /// "<theme>@live"), to compare a copy with the theme it was copied from.
    pub from: String,
    /// The new side, named the same way.
    pub to: String,
}

/// `revert_theme` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Revert {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// The revision number to go back to.
    pub to: u64,
    /// "edits_only" (re-apply that revision's own edits onto the newest files) or "exact"
    /// (that revision's whole tree, older files included). Required when that revision's
    /// file base is not the newest; the refusal says what differs.
    #[serde(default)]
    pub mode: Option<String>,
    /// What the change is, for the history.
    #[serde(default)]
    pub message: Option<String>,
    /// Put the reverted files into the draft to review and publish yourself, instead of
    /// publishing them now.
    #[serde(default)]
    pub into_draft: bool,
}

impl From<Revert> for (String, wire::RevertTo) {
    fn from(args: Revert) -> Self {
        (
            args.theme,
            wire::RevertTo {
                to: args.to,
                mode: args.mode,
                message: args.message,
                into_draft: args.into_draft,
            },
        )
    }
}

/// `rebase_theme` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Rebase {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// Rebase onto this server's own files instead of the live revision: the base hash
    /// list_themes showed as `base.this_server_base`, which must still be this server's.
    /// Those files become the newest base only when the draft is published.
    #[serde(default)]
    pub onto_disk_base: Option<String>,
    /// true: rebase onto the live revision (and a waiting deploy's files) whatever this
    /// server's files are. Not with `onto_disk_base`.
    #[serde(default)]
    pub onto_live: bool,
}

/// A theme's changes to export, and in which form.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Export {
    /// The theme's id, as list_themes gives it.
    pub theme: String,
    /// Which state: "live" (the default), "draft", or a revision number ("3" or "r3").
    #[serde(default)]
    pub from: Option<String>,
    /// "patch" (the default): a patch and the changed files as JSON. "zip": a zip archive,
    /// base64-encoded in `zip_base64`.
    #[serde(default)]
    pub format: Option<String>,
    /// With "zip" only: "changes" (the default; the changed files, deletions listed in
    /// `deleted` and in the archive's comment) or "theme" (every file, a whole theme folder
    /// that import_theme or another site can import).
    #[serde(default)]
    pub scope: Option<String>,
}

/// A theme archive to import.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Import {
    /// The zip archive, base64-encoded (standard alphabet, padded).
    pub zip_base64: String,
    /// The message for the new theme's revision 1 (default "Imported from a zip archive").
    #[serde(default)]
    pub message: Option<String>,
}
