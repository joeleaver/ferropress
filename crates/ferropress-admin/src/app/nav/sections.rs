//! The sidebar's shape: the flat entry list ([`super::nav_entries`]) folded
//! into headed groups, each entry carrying the sub-entries listed under it.
//! Pure, so the grouping and the open/closed state of a sub-list are tested
//! with the rest of the model.

use super::{NavEntry, NavGroup, NavTarget, is_active};

/// One headed group of the sidebar.
#[derive(Clone, PartialEq, Debug)]
pub(in crate::app) struct NavSection {
    pub(in crate::app) group: NavGroup,
    pub(in crate::app) items: Vec<NavItem>,
}

/// One top-level entry and the entries listed under it.
#[derive(Clone, PartialEq, Debug)]
pub(in crate::app) struct NavItem {
    pub(in crate::app) entry: NavEntry,
    pub(in crate::app) children: Vec<NavEntry>,
}

impl NavItem {
    /// The rendered list's key: the entry's, plus its children's, so an item
    /// whose sub-list changed (the vocabulary loaded, a taxonomy was renamed)
    /// is rendered afresh.
    pub(in crate::app) fn key(&self) -> String {
        let mut key = self.entry.key();
        for child in &self.children {
            key.push('/');
            key.push_str(&child.key());
        }
        key
    }

    /// Whether the sub-list shows: while the entry itself or one of its
    /// children is the active screen. Elsewhere only the top-level entry shows,
    /// which keeps the sidebar short.
    pub(in crate::app) fn is_open(&self, active: &Option<NavTarget>) -> bool {
        !self.children.is_empty()
            && (is_active(&self.entry.target, active)
                || self.children.iter().any(|c| is_active(&c.target, active)))
    }
}

/// Fold `entries` (display order, parents before their children) into the
/// sidebar's groups. A group nobody can see any entry of is left out.
pub(in crate::app) fn nav_sections(entries: &[NavEntry]) -> Vec<NavSection> {
    let mut sections: Vec<NavSection> = Vec::new();
    for entry in entries {
        if sections.last().map(|s| s.group) != Some(entry.group) {
            sections.push(NavSection {
                group: entry.group,
                items: Vec::new(),
            });
        }
        let Some(section) = sections.last_mut() else {
            continue;
        };
        let parent = entry
            .parent
            .as_ref()
            .and_then(|p| section.items.iter_mut().find(|i| &i.entry.target == p));
        match parent {
            Some(parent) => parent.children.push(entry.clone()),
            None => section.items.push(NavItem {
                entry: entry.clone(),
                children: Vec::new(),
            }),
        }
    }
    sections
}
