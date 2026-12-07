//! Reading the records: a theme's state, its revisions, its draft, and a file or the whole
//! tree as of any of them (what revert, diff and view-as-of build on).

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::value::Object;

use super::StoredThemes;
use super::blobs::{load_tree, read_entry};
use super::diff::Side;
use super::error::{Result, StoredThemeError};
use super::records::{
    DRAFT_TYPE, Draft, REVISION_TYPE, Revision, STATE_TYPE, Source, ThemeState, revision_key, s,
    type_name,
};
use super::tree::Tree;
use crate::themes::files::ThemeFiles;

/// Which tree of a theme to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// The live revision.
    Live,
    /// The draft.
    Draft,
    /// Revision number `n`.
    Revision(u64),
}

impl std::fmt::Display for At {
    /// As a person names the state: `live`, `draft`, `r3`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Live => f.write_str("live"),
            Self::Draft => f.write_str("draft"),
            Self::Revision(n) => write!(f, "r{n}"),
        }
    }
}

/// A page of the timeline: newest first, at most `limit` revisions numbered below `before`,
/// only those of `source` if given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisionQuery {
    pub limit: usize,
    pub before: Option<u64>,
    pub source: Option<Source>,
}

impl Default for RevisionQuery {
    /// The timeline's default page: the newest 20.
    fn default() -> Self {
        Self {
            limit: 20,
            before: None,
            source: None,
        }
    }
}

/// One file as of a tree: its entry and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAt {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub bytes: Vec<u8>,
}

impl StoredThemes {
    /// The theme's lineage head, if it has one (a deleted store-owned theme included).
    pub async fn state(&self, theme_id: &str) -> Result<Option<ThemeState>> {
        self.find_one(STATE_TYPE, "theme_id", theme_id)
            .await?
            .as_ref()
            .map(ThemeState::from_row)
            .transpose()
    }

    /// The theme's lineage head, refusing a theme with no lineage or a deleted one: what
    /// every write starts from.
    pub(super) async fn writable_state(&self, theme_id: &str) -> Result<ThemeState> {
        match self.state(theme_id).await? {
            Some(state) if state.deleted_at.is_none() => Ok(state),
            Some(_) => Err(StoredThemeError::NotFound(format!(
                "theme {theme_id} is deleted"
            ))),
            None => Err(StoredThemeError::NotFound(format!(
                "theme {theme_id} has no stored revisions"
            ))),
        }
    }

    /// Revision `number` of the theme.
    pub async fn revision(&self, theme_id: &str, number: u64) -> Result<Revision> {
        match self
            .find_one(REVISION_TYPE, "key", &revision_key(theme_id, number))
            .await?
        {
            Some(obj) => Revision::from_row(&obj),
            None => Err(StoredThemeError::NotFound(format!(
                "theme {theme_id} has no revision {number}"
            ))),
        }
    }

    /// A page of the theme's timeline (see [`RevisionQuery`]).
    pub async fn list_revisions(
        &self,
        theme_id: &str,
        query: RevisionQuery,
    ) -> Result<Vec<Revision>> {
        let rows = self
            .store
            .filter(FilterSpec {
                type_name: type_name(REVISION_TYPE),
                field: "theme_id".to_owned(),
                op: Compare::Eq,
                value: s(theme_id),
                limit: None,
            })
            .await?;
        let mut revisions = rows
            .iter()
            .map(Revision::from_row)
            .collect::<Result<Vec<_>>>()?;
        revisions.retain(|r| {
            query.before.is_none_or(|b| r.number < b) && query.source.is_none_or(|s| r.source == s)
        });
        revisions.sort_by_key(|r| std::cmp::Reverse(r.number));
        revisions.truncate(query.limit);
        Ok(revisions)
    }

    /// The theme's draft, if it has one. A row opened with nothing written to it yet
    /// (version 0; see [`Draft`]) is no draft.
    pub async fn draft(&self, theme_id: &str) -> Result<Option<Draft>> {
        Ok(self
            .draft_row(theme_id)
            .await?
            .filter(|draft| draft.version > 0))
    }

    /// The theme's draft row as stored, an opened (version 0) one included.
    pub(super) async fn draft_row(&self, theme_id: &str) -> Result<Option<Draft>> {
        self.find_one(DRAFT_TYPE, "theme_id", theme_id)
            .await?
            .as_ref()
            .map(Draft::from_row)
            .transpose()
    }

    /// The tree of the theme as of `at`.
    pub async fn tree_at(&self, theme_id: &str, at: At) -> Result<Tree> {
        Ok(match at {
            At::Draft => {
                self.draft(theme_id)
                    .await?
                    .ok_or_else(|| {
                        StoredThemeError::NotFound(format!("theme {theme_id} has no draft"))
                    })?
                    .tree
            }
            At::Live => {
                let state = self.state(theme_id).await?.ok_or_else(|| {
                    StoredThemeError::NotFound(format!("theme {theme_id} has no stored revisions"))
                })?;
                self.revision(theme_id, state.live).await?.tree
            }
            At::Revision(n) => self.revision(theme_id, n).await?.tree,
        })
    }

    /// One file of the theme as of `at`.
    pub async fn read_file(&self, theme_id: &str, at: At, path: &str) -> Result<FileAt> {
        self.read_file_on(theme_id, Side::Tree(at), path).await
    }

    /// Every file of the theme as of `at`, as the loader's file map.
    pub async fn files_at(&self, theme_id: &str, at: At) -> Result<ThemeFiles> {
        self.files_on(theme_id, Side::Tree(at)).await
    }

    /// Every file of `tree` (one [`tree_at`](Self::tree_at) read), as the loader's file
    /// map. A caller that keys on the tree's hash reads the tree once and its files from it,
    /// so the bytes it gets are the tree it keyed on.
    pub async fn files_of(&self, tree: &Tree) -> Result<ThemeFiles> {
        load_tree(self.blobs.as_ref(), tree).await
    }

    /// One file of the theme on `side`: [`read_file`](Self::read_file), or the file as the
    /// base a tree sits on has it (the admin's "view the files' version").
    pub async fn read_file_on(&self, theme_id: &str, side: Side, path: &str) -> Result<FileAt> {
        let tree = self.tree_of(theme_id, side).await?;
        let entry = tree.get(path).ok_or_else(|| {
            StoredThemeError::NotFound(format!("{path} is not in theme {theme_id} as of {side}"))
        })?;
        Ok(FileAt {
            path: path.to_owned(),
            sha256: entry.sha256.clone(),
            size: entry.size,
            bytes: read_entry(self.blobs.as_ref(), path, entry).await?,
        })
    }

    /// Every file of the theme on `side`, as the loader's file map: what the validation gate
    /// takes for a tree or a base.
    pub async fn files_on(&self, theme_id: &str, side: Side) -> Result<ThemeFiles> {
        let tree = self.tree_of(theme_id, side).await?;
        load_tree(self.blobs.as_ref(), &tree).await
    }

    /// The one row of `type_` whose unique `field` is `value`.
    pub(super) async fn find_one(
        &self,
        type_: &str,
        field: &str,
        value: &str,
    ) -> Result<Option<Object>> {
        let mut rows = self
            .store
            .filter(FilterSpec {
                type_name: type_name(type_),
                field: field.to_owned(),
                op: Compare::Eq,
                value: s(value),
                limit: Some(1),
            })
            .await?;
        Ok(rows.pop())
    }
}
