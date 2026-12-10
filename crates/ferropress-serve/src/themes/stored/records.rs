//! The stored-theme records (`docs/design/theme-editing-history.md`, section 11.2) as Rust
//! values, and their conversion to and from store rows.
//!
//! A JSON field that holds "nothing" (`pending_rebase`, `deploy`, `revert`, ...) is written
//! as a field-level `Null`, never as a JSON `null`, which the remote store cannot write; a
//! row without the field, or with `Null`, reads as `None`.

use ferropress_core::actor::{Credential, TokenRef};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use serde_json::Value as Json;

use super::error::{Result, StoredThemeError};
use super::resolutions::{ConflictResolution, resolutions_from_json, resolutions_to_json};
use super::tree::{Changes, Tree};

/// The type names of the records.
pub const REVISION_TYPE: &str = "ThemeRevision";
pub const STATE_TYPE: &str = "ThemeState";
pub const DRAFT_TYPE: &str = "ThemeDraft";
pub const OBJECT_TYPE: &str = "ThemeObject";
pub const BASE_TYPE: &str = "ThemeBase";

pub(super) fn type_name(name: &str) -> TypeName {
    TypeName(name.to_owned())
}

/// What made a revision (section 11.1), shown in history as a badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Deploy,
    Admin,
    Mcp,
    /// A one-shot server command (`Credential::Cli`).
    Cli,
    Revert,
    Fork,
    Import,
}

impl Source {
    /// The source of a person's publish: the channel their credential came through
    /// (`admin` for the session cookie, `mcp` for an API token, `cli` for a server
    /// command; section 5.3).
    pub fn of(credential: &Credential) -> Self {
        match credential {
            Credential::Session => Self::Admin,
            Credential::Token(_) => Self::Mcp,
            Credential::Cli => Self::Cli,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deploy => "deploy",
            Self::Admin => "admin",
            Self::Mcp => "mcp",
            Self::Cli => "cli",
            Self::Revert => "revert",
            Self::Fork => "fork",
            Self::Import => "import",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "deploy" => Self::Deploy,
            "admin" => Self::Admin,
            "mcp" => Self::Mcp,
            "cli" => Self::Cli,
            "revert" => Self::Revert,
            "fork" => Self::Fork,
            "import" => Self::Import,
            _ => return None,
        })
    }
}

/// How a revert treats files a deploy changed since the revision (section 11.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevertMode {
    Exact,
    EditsOnly,
}

impl RevertMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::EditsOnly => "edits_only",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "exact" => Some(Self::Exact),
            "edits_only" => Some(Self::EditsOnly),
            _ => None,
        }
    }
}

/// Whether a theme's lineage started from a folder or lives only in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Files,
    Store,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Store => "store",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "files" => Some(Self::Files),
            "store" => Some(Self::Store),
            _ => None,
        }
    }
}

/// One revision (section 11.2). Immutable once written.
#[derive(Debug, Clone, PartialEq)]
pub struct Revision {
    pub id: ObjectId,
    pub theme_id: String,
    pub number: u64,
    /// The revision live when this one was published; 0 for r1.
    pub parent: u64,
    pub source: Source,
    pub tree: Tree,
    pub tree_hash: String,
    /// The file base it sits on; `""` for a store-owned theme.
    pub base_hash: String,
    pub changes: Changes,
    pub message: String,
    /// Epoch milliseconds, UTC.
    pub created_at: i64,
    /// The author's name as it was when they made it; `""` for the system.
    pub author_name: String,
    /// The token used, as [`TokenRef::to_field`] stores it; `""` for an admin session or
    /// the system. [`Revision::token`] reads it back.
    pub via_token: String,
    /// For a revert, the revision reverted to; else 0.
    pub reverted_to: u64,
    pub revert_mode: Option<RevertMode>,
    /// For a deploy: `{ base_hash, first_boot_at, merged }`.
    pub deploy: Option<Json>,
    /// For r1 of a fork: the source theme id; else `""`.
    pub forked_from_theme: String,
    /// For r1 of a fork: `{ theme_id, number, tree_hash, ferropress_version }`.
    pub forked_from: Option<Json>,
    /// The conflict resolutions in force in this revision: a person's choice of a file's
    /// version that the tree still holds ([`super::resolutions`]).
    pub resolutions: Vec<ConflictResolution>,
}

/// A theme's lineage head (section 11.2). Every write that moves the lineage bumps `rev`, and
/// every such update is guarded on it. The one exception is the runtime-failure report
/// (section 4.4): it is guarded on, and bumps, its own `failures_rev`, so an instance
/// recording failures never makes a publish, revert or deploy lose its `rev` guard.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeState {
    pub id: ObjectId,
    pub theme_id: String,
    pub origin: Origin,
    pub name: String,
    /// The highest revision number allocated.
    pub head: u64,
    /// The live revision's number.
    pub live: u64,
    pub newest_base: String,
    pub newest_built_at: Option<i64>,
    /// `{ from_base, onto }` while a deploy's rebase waits (section 3.4, step 4).
    pub pending_rebase: Option<Json>,
    /// The live revision's runtime failures (section 4.4), as
    /// [`RuntimeFailures`](super::RuntimeFailures) writes them: `null` until a live
    /// revision first fell back.
    pub runtime_failures: Option<Json>,
    /// Bumped by every write of `runtime_failures`, which is guarded on it.
    pub failures_rev: u64,
    pub deleted_at: Option<i64>,
    pub rev: u64,
}

/// A draft's pending revert (section 11.4): publishing the draft records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftRevert {
    pub to: u64,
    pub mode: RevertMode,
}

/// The one draft of a theme (section 4.1). Every write bumps `version`.
///
/// A draft row at version 0 is one opened with nothing written to it yet: a first write
/// opens the row in a transaction of its own, so that its write, in the next, can name the
/// row in its audit record. Until a write lands it is no draft at all:
/// [`StoredThemes::draft`](super::StoredThemes::draft) and every read and write treat it as
/// absent, and the next first write takes it over (bringing it up to date first).
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub id: ObjectId,
    pub theme_id: String,
    pub version: u64,
    /// The live revision it started from.
    pub from_revision: u64,
    /// The file base it started from.
    pub from_base: String,
    /// An older base a person chose (section 3.4, step 5); else `""`.
    pub chosen_base: String,
    /// The newest base when `chosen_base` was chosen; publish is guarded on it.
    pub newest_at_choice: String,
    pub revert: Option<DraftRevert>,
    pub tree: Tree,
    /// Paths still to resolve, each with base, ours and theirs (written by the rebase).
    pub conflicts: Option<Json>,
    /// The conflicts a person resolved in this draft, and how; publishing it records the
    /// ones its tree still holds in the revision ([`super::resolutions`]).
    pub resolutions: Vec<ConflictResolution>,
}

impl Draft {
    /// Whether the draft still holds conflicts to resolve.
    pub fn has_conflicts(&self) -> bool {
        match &self.conflicts {
            None | Some(Json::Null) => false,
            Some(Json::Array(a)) => !a.is_empty(),
            Some(Json::Object(o)) => !o.is_empty(),
            Some(_) => true,
        }
    }

    /// The conflicts the draft still holds, each with its base, ours and theirs, in the
    /// order the rebase recorded them. A malformed record is a store fault.
    pub fn conflict_list(&self) -> super::error::Result<Vec<super::merge::FileConflict>> {
        super::merge::conflicts_from_json(self.conflicts.as_ref())
    }

    /// The file base a revision published from this draft sits on.
    pub fn publish_base(&self) -> &str {
        if self.chosen_base.is_empty() {
            &self.from_base
        } else {
            &self.chosen_base
        }
    }
}

// --- rows -----------------------------------------------------------------------------

pub(super) fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

/// A JSON value, or a field-level `Null` for "none" (see the module docs).
pub(super) fn opt_json(v: &Option<Json>) -> Value {
    match v {
        None | Some(Json::Null) => Value::Null,
        Some(j) => Value::Json(j.clone()),
    }
}

pub(super) fn opt_time(v: Option<i64>) -> Value {
    v.map_or(Value::Null, Value::DateTime)
}

/// Field readers that refuse a value of the wrong type and read an absent field as empty.
struct Row<'a>(&'a Object);

impl Row<'_> {
    fn wrong(&self, field: &str, want: &str) -> StoredThemeError {
        StoredThemeError::corrupt(format!(
            "{} {}: field {field} is not a {want}",
            self.0.type_name.as_str(),
            self.0.id.0
        ))
    }

    fn string(&self, field: &str) -> Result<String> {
        match self.0.get(field) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(v)) => Ok(v.clone()),
            Some(_) => Err(self.wrong(field, "string")),
        }
    }

    fn u64(&self, field: &str) -> Result<u64> {
        match self.0.get(field) {
            None | Some(Value::Null) => Ok(0),
            Some(Value::U64(v)) => Ok(*v),
            Some(_) => Err(self.wrong(field, "u64")),
        }
    }

    fn time(&self, field: &str) -> Result<Option<i64>> {
        match self.0.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::DateTime(v)) => Ok(Some(*v)),
            Some(_) => Err(self.wrong(field, "date-time")),
        }
    }

    fn json(&self, field: &str) -> Result<Option<Json>> {
        match self.0.get(field) {
            None | Some(Value::Null) | Some(Value::Json(Json::Null)) => Ok(None),
            Some(Value::Json(v)) => Ok(Some(v.clone())),
            Some(_) => Err(self.wrong(field, "JSON value")),
        }
    }

    fn tree(&self, field: &str) -> Result<Tree> {
        match self.json(field)? {
            Some(j) => Tree::from_json(&j),
            None => Err(self.wrong(field, "tree")),
        }
    }
}

impl Revision {
    /// The token the revision was made with, if any.
    pub fn token(&self) -> Option<TokenRef> {
        TokenRef::from_field(&self.via_token)
    }

    /// The row's fields (the `author` relation is staged beside the row, in the same
    /// transaction; `ferropress_core::theme_audit::stage_author`).
    pub(super) fn fields(&self) -> FieldMap {
        FieldMap::from([
            (
                "key".to_owned(),
                s(&revision_key(&self.theme_id, self.number)),
            ),
            ("theme_id".to_owned(), s(&self.theme_id)),
            ("number".to_owned(), Value::U64(self.number)),
            ("parent".to_owned(), Value::U64(self.parent)),
            ("source".to_owned(), s(self.source.as_str())),
            ("tree".to_owned(), Value::Json(self.tree.to_json())),
            ("tree_hash".to_owned(), s(&self.tree_hash)),
            ("base_hash".to_owned(), s(&self.base_hash)),
            ("changes".to_owned(), Value::Json(self.changes.to_json())),
            ("message".to_owned(), s(&self.message)),
            ("created_at".to_owned(), Value::DateTime(self.created_at)),
            ("author_name".to_owned(), s(&self.author_name)),
            ("via_token".to_owned(), s(&self.via_token)),
            ("reverted_to".to_owned(), Value::U64(self.reverted_to)),
            (
                "revert_mode".to_owned(),
                s(self.revert_mode.map_or("", RevertMode::as_str)),
            ),
            ("deploy".to_owned(), opt_json(&self.deploy)),
            ("forked_from_theme".to_owned(), s(&self.forked_from_theme)),
            ("forked_from".to_owned(), opt_json(&self.forked_from)),
            (
                "resolutions".to_owned(),
                opt_json(&resolutions_to_json(&self.resolutions)),
            ),
        ])
    }

    pub(super) fn from_row(obj: &Object) -> Result<Self> {
        let r = Row(obj);
        let source = r.string("source")?;
        let mode = r.string("revert_mode")?;
        Ok(Self {
            id: obj.id,
            theme_id: r.string("theme_id")?,
            number: r.u64("number")?,
            parent: r.u64("parent")?,
            source: Source::parse(&source).ok_or_else(|| r.wrong("source", "known source"))?,
            tree: r.tree("tree")?,
            tree_hash: r.string("tree_hash")?,
            base_hash: r.string("base_hash")?,
            changes: match r.json("changes")? {
                Some(j) => Changes::from_json(&j)?,
                None => return Err(r.wrong("changes", "change list")),
            },
            message: r.string("message")?,
            created_at: r.time("created_at")?.unwrap_or_default(),
            author_name: r.string("author_name")?,
            via_token: r.string("via_token")?,
            reverted_to: r.u64("reverted_to")?,
            revert_mode: match mode.as_str() {
                "" => None,
                m => Some(RevertMode::parse(m).ok_or_else(|| r.wrong("revert_mode", "mode"))?),
            },
            deploy: r.json("deploy")?,
            forked_from_theme: r.string("forked_from_theme")?,
            forked_from: r.json("forked_from")?,
            resolutions: resolutions_from_json(r.json("resolutions")?.as_ref())?,
        })
    }
}

/// A revision's unique key, `"<theme_id>/<number>"`: a second guard on numbering (11.3).
pub fn revision_key(theme_id: &str, number: u64) -> String {
    format!("{theme_id}/{number}")
}

impl ThemeState {
    pub(super) fn from_row(obj: &Object) -> Result<Self> {
        let r = Row(obj);
        let origin = r.string("origin")?;
        Ok(Self {
            id: obj.id,
            theme_id: r.string("theme_id")?,
            origin: Origin::parse(&origin).ok_or_else(|| r.wrong("origin", "known origin"))?,
            name: r.string("name")?,
            head: r.u64("head")?,
            live: r.u64("live")?,
            newest_base: r.string("newest_base")?,
            newest_built_at: r.time("newest_built_at")?,
            pending_rebase: r.json("pending_rebase")?,
            runtime_failures: r.json("runtime_failures")?,
            failures_rev: r.u64("failures_rev")?,
            deleted_at: r.time("deleted_at")?,
            rev: r.u64("rev")?,
        })
    }
}

impl Draft {
    pub(super) fn fields(&self) -> FieldMap {
        FieldMap::from([
            ("theme_id".to_owned(), s(&self.theme_id)),
            ("version".to_owned(), Value::U64(self.version)),
            ("from_revision".to_owned(), Value::U64(self.from_revision)),
            ("from_base".to_owned(), s(&self.from_base)),
            ("chosen_base".to_owned(), s(&self.chosen_base)),
            ("newest_at_choice".to_owned(), s(&self.newest_at_choice)),
            (
                "revert".to_owned(),
                opt_json(
                    &self
                        .revert
                        .map(|r| serde_json::json!({ "to": r.to, "mode": r.mode.as_str() })),
                ),
            ),
            ("tree".to_owned(), Value::Json(self.tree.to_json())),
            ("conflicts".to_owned(), opt_json(&self.conflicts)),
            (
                "resolutions".to_owned(),
                opt_json(&resolutions_to_json(&self.resolutions)),
            ),
        ])
    }

    pub(super) fn from_row(obj: &Object) -> Result<Self> {
        let r = Row(obj);
        let revert = match r.json("revert")? {
            None => None,
            Some(j) => {
                let to = j.get("to").and_then(Json::as_u64);
                let mode = j
                    .get("mode")
                    .and_then(Json::as_str)
                    .and_then(RevertMode::parse);
                match (to, mode) {
                    (Some(to), Some(mode)) => Some(DraftRevert { to, mode }),
                    _ => return Err(r.wrong("revert", "{to, mode} object")),
                }
            }
        };
        Ok(Self {
            id: obj.id,
            theme_id: r.string("theme_id")?,
            version: r.u64("version")?,
            from_revision: r.u64("from_revision")?,
            from_base: r.string("from_base")?,
            chosen_base: r.string("chosen_base")?,
            newest_at_choice: r.string("newest_at_choice")?,
            revert,
            tree: r.tree("tree")?,
            conflicts: r.json("conflicts")?,
            resolutions: resolutions_from_json(r.json("resolutions")?.as_ref())?,
        })
    }
}

/// A `ThemeObject` row: a blob's reference count (section 11.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectRef {
    pub id: ObjectId,
    pub sha256: String,
    pub refs: u64,
    pub deleting: bool,
}

impl ObjectRef {
    pub(super) fn from_row(obj: &Object) -> Result<Self> {
        let r = Row(obj);
        Ok(Self {
            id: obj.id,
            sha256: r.string("sha256")?,
            refs: r.u64("refs")?,
            deleting: match obj.get("deleting") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(r.wrong("deleting", "Bool")),
            },
        })
    }
}

/// A file base this site has seen (section 3.3): a file theme's folder tree, recorded by the
/// first instance that booted with it, its bytes snapshotted as blobs (each counted in its
/// `ThemeObject`, like a revision's).
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeBase {
    pub id: ObjectId,
    /// The folder's tree hash: the base's identity.
    pub tree_hash: String,
    pub theme_id: String,
    pub tree: Tree,
    /// When an instance first booted with it (epoch milliseconds, UTC).
    pub first_seen: i64,
    /// When it last became the theme's newest base; `None` if it never has (a base whose
    /// build stamp was older than the newest's). Orders "earlier" in section 3.4, step 3.
    pub newest_since: Option<i64>,
    /// The build stamp of the image that brought it (`--themes-built-at`, Q11), if any.
    pub built_at: Option<i64>,
}

impl ThemeBase {
    pub(super) fn fields(&self) -> FieldMap {
        FieldMap::from([
            ("tree_hash".to_owned(), s(&self.tree_hash)),
            ("theme_id".to_owned(), s(&self.theme_id)),
            ("tree".to_owned(), Value::Json(self.tree.to_json())),
            ("first_seen".to_owned(), Value::DateTime(self.first_seen)),
            ("newest_since".to_owned(), opt_time(self.newest_since)),
            ("built_at".to_owned(), opt_time(self.built_at)),
        ])
    }

    pub(super) fn from_row(obj: &Object) -> Result<Self> {
        let r = Row(obj);
        Ok(Self {
            id: obj.id,
            tree_hash: r.string("tree_hash")?,
            theme_id: r.string("theme_id")?,
            tree: r.tree("tree")?,
            first_seen: r.time("first_seen")?.unwrap_or_default(),
            newest_since: r.time("newest_since")?,
            built_at: r.time("built_at")?,
        })
    }
}
