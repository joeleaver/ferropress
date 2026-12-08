//! The wire shapes of forks and lineage (`docs/design/theme-editing-surface.md`, section 7.2,
//! `fork_theme` and `get_theme_lineage`), re-exported from [`super::wire`].

use serde::{Deserialize, Serialize};

use ferropress_serve::themes::gate::Issue;

use super::wire::Rev;

/// A fork (`fork_theme`; `POST /admin/api/themes/{id}/fork`).
#[derive(Debug, Clone, Deserialize)]
pub struct ForkTheme {
    /// The revision to copy; the live one if absent. The built-in takes none.
    #[serde(default)]
    pub revision: Option<u64>,
    /// The new theme's id: free, and a theme id (ASCII letters, digits, `-`, `_`).
    pub new_id: String,
    /// The new theme's display name.
    pub name: String,
}

/// A fork made: the new theme's id and its revision 1, with the gate's warnings.
#[derive(Debug, Clone, Serialize)]
pub struct ForkedDto {
    pub id: String,
    pub revision: Rev,
    pub warnings: Vec<Issue>,
}

/// A theme's lineage across forks (`get_theme_lineage`).
#[derive(Debug, Clone, Serialize)]
pub struct LineageDto {
    /// From the root (a file theme or the built-in) down to the theme this one was forked
    /// from; empty for a theme that is no fork.
    pub ancestors: Vec<AncestorDto>,
    /// Every theme forked from this one, directly or through other forks, breadth first.
    pub descendants: Vec<DescendantDto>,
}

/// One ancestor.
#[derive(Debug, Clone, Serialize)]
pub struct AncestorDto {
    pub theme: String,
    pub name: String,
    /// The revision the next theme down the chain was forked from; `null` for the built-in.
    pub revision: Option<u64>,
    pub deleted: bool,
    /// The built-in theme, which has no revisions.
    pub built_in: bool,
    /// For the built-in, the Ferropress version its templates came from.
    pub ferropress_version: Option<String>,
}

/// One descendant.
#[derive(Debug, Clone, Serialize)]
pub struct DescendantDto {
    pub theme: String,
    pub name: String,
    /// The revision of `forked_from_theme` it was forked at.
    pub forked_from_revision: u64,
    pub deleted: bool,
    /// The theme it was forked from: the theme asked about for a direct fork, else another
    /// descendant listed before it.
    pub forked_from_theme: String,
    /// 1 for a direct fork, 2 for a fork of a fork, and so on.
    pub depth: u32,
    /// Whether it lives only in the store, with no folder of its own: every fork does, so
    /// deleting it (`delete_theme`) is open to it while it is not the active theme.
    pub store_owned: bool,
}
