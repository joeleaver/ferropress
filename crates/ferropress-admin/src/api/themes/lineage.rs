//! Forks and lineage (surface section 7.1, P3): the fork request and its answer, a
//! theme's ancestors and descendants, and where a fork came from, mirroring
//! `ferropress-http/src/admin/themes/wire_lineage.rs`.

use serde::{Deserialize, Serialize};

use super::{Issue, Rev};

/// `POST …/fork`: copy a revision (the live one if `revision` is `None`; the built-in
/// takes none) into a new theme kept in the site's store.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForkTheme {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    pub new_id: String,
    pub name: String,
}

/// A fork made: the new theme's id, its revision 1 and the gate's warnings.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Forked {
    pub id: String,
    pub revision: Rev,
    #[serde(default)]
    pub warnings: Vec<Issue>,
}

/// Where revision 1 of a fork came from (history section 11).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ForkedFrom {
    pub theme_id: String,
    /// The source's label when it was forked.
    #[serde(default)]
    pub name: String,
    /// The source's revision; 0 for the built-in.
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub ferropress_version: String,
}

impl ForkedFrom {
    /// The source as a person names it: its label, else its id.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            &self.theme_id
        } else {
            &self.name
        }
    }
}

/// `GET …/lineage`: where a theme came from and what was forked from it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Lineage {
    /// Root first (a file theme or the built-in), down to the theme this one was forked
    /// from; empty for a theme that is no fork.
    #[serde(default)]
    pub ancestors: Vec<Ancestor>,
    /// Every theme forked from this one, directly or through other forks, breadth first.
    #[serde(default)]
    pub descendants: Vec<Descendant>,
}

impl Lineage {
    /// Nothing to draw: no ancestor and no fork.
    pub fn is_empty(&self) -> bool {
        self.ancestors.is_empty() && self.descendants.is_empty()
    }
}

/// One ancestor.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Ancestor {
    pub theme: String,
    #[serde(default)]
    pub name: String,
    /// The revision the next theme down the chain was forked from; `None` for the
    /// built-in.
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub built_in: bool,
    /// For the built-in, the Ferropress version its templates came from.
    #[serde(default)]
    pub ferropress_version: Option<String>,
}

/// One descendant.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Descendant {
    pub theme: String,
    #[serde(default)]
    pub name: String,
    /// The revision of `forked_from_theme` it was forked at.
    #[serde(default)]
    pub forked_from_revision: u64,
    #[serde(default)]
    pub deleted: bool,
    /// The theme it was forked from: the theme asked about for a direct fork, else
    /// another descendant listed before it.
    #[serde(default)]
    pub forked_from_theme: String,
    /// 1 for a direct fork, 2 for a fork of a fork, and so on.
    #[serde(default)]
    pub depth: u32,
    /// It lives only in the site's store (no folder on disk), so nothing can bring
    /// it back but a restore.
    #[serde(default)]
    pub store_owned: bool,
}
