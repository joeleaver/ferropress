//! Lineage across themes (`docs/design/theme-editing-history.md`, section 11.6): a fork's
//! revision 1 records the theme and revision it came from ([`ForkedFrom`]); following that
//! pointer up gives a theme's ancestors, and the `forked_from_theme` index on revisions gives
//! the themes forked from it, down. Deleted themes keep their state and revisions, so both
//! directions follow through them, marked deleted.

use std::collections::{BTreeSet, VecDeque};

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_render_form::DEFAULT_THEME;
use serde_json::{Value as Json, json};

use super::StoredThemes;
use super::error::{Result, StoredThemeError};
use super::records::{Origin, REVISION_TYPE, Revision, s, type_name};

/// What r1 of a fork records about its source (`Revision::forked_from`, section 11.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkedFrom {
    /// The source theme's id; the built-in's id for a fork of the built-in.
    pub theme_id: String,
    /// The source's display name when it was forked, so the lineage can name a source with
    /// no state of its own (the built-in).
    pub name: String,
    /// The source revision's number; 0 for the built-in, which has no revisions.
    pub number: u64,
    /// The source tree's hash: the fork's r1 tree differs from it only in `theme.toml`.
    pub tree_hash: String,
    /// The Ferropress version that made the fork (for the built-in, the version whose
    /// templates it copied).
    pub ferropress_version: String,
}

impl ForkedFrom {
    /// Whether the source is the built-in theme.
    pub fn is_built_in(&self) -> bool {
        self.number == 0 && self.theme_id == DEFAULT_THEME
    }

    pub fn to_json(&self) -> Json {
        json!({
            "theme_id": self.theme_id,
            "name": self.name,
            "number": self.number,
            "tree_hash": self.tree_hash,
            "ferropress_version": self.ferropress_version,
        })
    }

    /// Read one back; `None` if `value` is not a fork record. `name` is optional, as a
    /// record without one names its source by id.
    pub fn from_json(value: &Json) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Json::as_str).map(str::to_owned);
        let theme_id = text("theme_id")?;
        Some(Self {
            name: text("name").unwrap_or_else(|| theme_id.clone()),
            number: value.get("number").and_then(Json::as_u64)?,
            tree_hash: text("tree_hash").unwrap_or_default(),
            ferropress_version: text("ferropress_version").unwrap_or_default(),
            theme_id,
        })
    }
}

impl Revision {
    /// For r1 of a fork, where it came from. A malformed record is a store fault.
    pub fn fork_source(&self) -> Result<Option<ForkedFrom>> {
        match &self.forked_from {
            None => Ok(None),
            Some(value) => ForkedFrom::from_json(value).map(Some).ok_or_else(|| {
                StoredThemeError::corrupt(format!(
                    "r{} of {} has a malformed forked_from: {value}",
                    self.number, self.theme_id
                ))
            }),
        }
    }
}

/// One ancestor of a theme: a theme some theme in its chain was forked from, and at which
/// revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ancestor {
    pub theme_id: String,
    pub name: String,
    /// The revision the next theme down the chain was forked from; `None` for the built-in.
    pub revision: Option<u64>,
    /// The built-in theme, recorded with [`ferropress_version`](Self::ferropress_version).
    pub built_in: bool,
    /// For the built-in, the Ferropress version its templates came from.
    pub ferropress_version: Option<String>,
    /// A deleted store-owned theme (still followable).
    pub deleted: bool,
}

/// One theme forked, directly or through other forks, from a theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descendant {
    pub theme_id: String,
    pub name: String,
    /// The theme it was forked from: the theme asked about, or another descendant.
    pub forked_from_theme: String,
    /// The revision of [`forked_from_theme`](Self::forked_from_theme) it was forked at.
    pub forked_from_revision: u64,
    /// 1 for a direct fork, 2 for a fork of a fork, and so on.
    pub depth: u32,
    pub deleted: bool,
    /// Whether it is store-owned (every fork is; kept for callers that act on the list).
    pub store_owned: bool,
}

/// A theme's lineage across forks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lineage {
    /// From the root (a file theme or the built-in) down to the theme this one was forked
    /// from; empty for a theme that is no fork.
    pub ancestors: Vec<Ancestor>,
    /// Every theme forked from this one, directly or not, breadth first: direct forks
    /// first, each level in id order.
    pub descendants: Vec<Descendant>,
}

impl StoredThemes {
    /// The lineage of `theme_id` (module docs). A theme with no stored lineage (the
    /// built-in, or a file theme not yet booted with storage) has no ancestors and may still
    /// have forks.
    pub async fn lineage(&self, theme_id: &str) -> Result<Lineage> {
        Ok(Lineage {
            ancestors: self.ancestors(theme_id).await?,
            descendants: self.descendants(theme_id).await?,
        })
    }

    /// Where `theme_id` came from, root first (see [`Lineage::ancestors`]).
    pub async fn ancestors(&self, theme_id: &str) -> Result<Vec<Ancestor>> {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::from([theme_id.to_owned()]);
        let mut current = theme_id.to_owned();
        loop {
            if self.state(&current).await?.is_none() {
                break;
            }
            let Some(source) = self.revision(&current, 1).await?.fork_source()? else {
                break;
            };
            // Ids are unique and never reused, so a real chain can't come back to a
            // theme it has passed; a corrupt one is refused there rather than run on.
            if !seen.insert(source.theme_id.clone()) {
                return Err(StoredThemeError::corrupt(format!(
                    "the fork chain of {theme_id} loops back to {}",
                    source.theme_id
                )));
            }
            let source_state = self.state(&source.theme_id).await?;
            let built_in = source.is_built_in() && source_state.is_none();
            chain.push(Ancestor {
                name: source_state
                    .as_ref()
                    .map_or_else(|| source.name.clone(), |s| s.name.clone()),
                revision: (!built_in).then_some(source.number),
                built_in,
                ferropress_version: built_in.then(|| source.ferropress_version.clone()),
                deleted: source_state
                    .as_ref()
                    .is_some_and(|s| s.deleted_at.is_some()),
                theme_id: source.theme_id.clone(),
            });
            current = source.theme_id;
        }
        chain.reverse();
        Ok(chain)
    }

    /// The themes forked directly from `theme_id`, in id order, deleted ones included:
    /// those whose revision 1 records it as `forked_from_theme`, found by that index.
    pub async fn forks_of(&self, theme_id: &str) -> Result<Vec<Descendant>> {
        let rows = self
            .store
            .filter(FilterSpec {
                type_name: type_name(REVISION_TYPE),
                field: "forked_from_theme".to_owned(),
                op: Compare::Eq,
                value: s(theme_id),
                limit: None,
            })
            .await?;
        let mut forks = Vec::with_capacity(rows.len());
        for row in &rows {
            let r1 = Revision::from_row(row)?;
            let source = r1.fork_source()?.ok_or_else(|| {
                StoredThemeError::corrupt(format!(
                    "r{} of {} names {theme_id} as its source but records no fork",
                    r1.number, r1.theme_id
                ))
            })?;
            let state = self.state(&r1.theme_id).await?.ok_or_else(|| {
                StoredThemeError::corrupt(format!(
                    "the fork {} has a revision but no state",
                    r1.theme_id
                ))
            })?;
            forks.push(Descendant {
                theme_id: r1.theme_id.clone(),
                name: state.name.clone(),
                forked_from_theme: theme_id.to_owned(),
                forked_from_revision: source.number,
                depth: 1,
                deleted: state.deleted_at.is_some(),
                store_owned: state.origin == Origin::Store,
            });
        }
        forks.sort_by(|a, b| a.theme_id.cmp(&b.theme_id));
        Ok(forks)
    }

    /// Every theme forked from `theme_id`, directly or through other forks (see
    /// [`Lineage::descendants`]).
    pub async fn descendants(&self, theme_id: &str) -> Result<Vec<Descendant>> {
        let mut out: Vec<Descendant> = Vec::new();
        let mut seen = BTreeSet::from([theme_id.to_owned()]);
        let mut queue = VecDeque::from([(theme_id.to_owned(), 0u32)]);
        while let Some((parent, depth)) = queue.pop_front() {
            for mut fork in self.forks_of(&parent).await? {
                // As in `ancestors`: only a corrupt record can name a theme twice.
                if !seen.insert(fork.theme_id.clone()) {
                    return Err(StoredThemeError::corrupt(format!(
                        "the forks of {theme_id} loop back to {}",
                        fork.theme_id
                    )));
                }
                fork.depth = depth + 1;
                queue.push_back((fork.theme_id.clone(), fork.depth));
                out.push(fork);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_record_round_trips_and_reads_without_a_name() {
        let record = ForkedFrom {
            theme_id: "bold".into(),
            name: "Bold".into(),
            number: 12,
            tree_hash: "abc".into(),
            ferropress_version: "0.4.0".into(),
        };
        assert_eq!(ForkedFrom::from_json(&record.to_json()), Some(record));
        let bare = ForkedFrom::from_json(&json!({"theme_id": "bold", "number": 3})).unwrap();
        assert_eq!((bare.name.as_str(), bare.number), ("bold", 3));
        assert_eq!(ForkedFrom::from_json(&json!({"number": 3})), None);
        assert!(
            ForkedFrom {
                number: 0,
                theme_id: DEFAULT_THEME.into(),
                ..bare
            }
            .is_built_in()
        );
    }
}
