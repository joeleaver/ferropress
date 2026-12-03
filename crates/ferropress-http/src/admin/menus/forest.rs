//! Whole-forest validation and ordering for the item-tree PUT: pure, in-memory, run
//! before any lock or write so a bad submission aborts without touching the store.

use std::collections::{HashMap, HashSet};

use ferropress_core::LinkTarget;

use super::model::MenuItemNode;
use super::store::{internal, sanitize_href};
use crate::admin::AdminError;

/// The deepest a menu may nest (ancestor count; `MAX_MENU_DEPTH + 1` rendered levels). Kept at
/// or below the theme render cap [`ferropress_serve::MAX_NAV_DEPTH`] so the admin can NEVER save a
/// menu deeper than the public theme can render: the nav is composed live into a recursive
/// template macro bounded by the theme sandbox's recursion limit, and a menu past that bound would
/// 500 every page site-wide. Real nav menus are 2-3 levels, so this is still generous.
pub(super) const MAX_MENU_DEPTH: usize = ferropress_serve::MAX_NAV_DEPTH - 1;

/// A hard cap on items per menu — a runaway/abusive submission guard.
pub(super) const MAX_MENU_ITEMS: usize = 500;

/// Validate the submitted forest in memory: unique non-empty client ids, every
/// `parent_client_id` present in the payload, no cycle, depth ≤ [`MAX_MENU_DEPTH`],
/// count ≤ [`MAX_MENU_ITEMS`], and every `Custom` URL allow-listed. A pure check so
/// the whole PUT aborts before touching the store.
pub(super) fn validate_forest(items: &[MenuItemNode]) -> Result<(), AdminError> {
    if items.len() > MAX_MENU_ITEMS {
        return Err(AdminError::BadRequest(format!(
            "a menu may hold at most {MAX_MENU_ITEMS} items"
        )));
    }

    let mut index: HashMap<&str, &MenuItemNode> = HashMap::with_capacity(items.len());
    for n in items {
        if n.client_id.trim().is_empty() {
            return Err(AdminError::BadRequest(
                "a menu item is missing its client_id".to_owned(),
            ));
        }
        if index.insert(n.client_id.as_str(), n).is_some() {
            return Err(AdminError::BadRequest(format!(
                "duplicate menu-item client_id {:?}",
                n.client_id
            )));
        }
    }

    // Walk each node's ancestor chain: every parent must exist, no cycle, bounded depth.
    for n in items {
        let mut depth = 0usize;
        let mut seen: HashSet<&str> = HashSet::new();
        seen.insert(n.client_id.as_str());
        let mut cur = n.parent_client_id.as_deref();
        while let Some(pc) = cur {
            if !seen.insert(pc) {
                return Err(AdminError::BadRequest(
                    "menu items form a parent cycle".to_owned(),
                ));
            }
            let parent = index.get(pc).ok_or_else(|| {
                AdminError::BadRequest(format!(
                    "menu item {:?} references a missing parent {:?}",
                    n.client_id, pc
                ))
            })?;
            depth += 1;
            if depth > MAX_MENU_DEPTH {
                return Err(AdminError::BadRequest(format!(
                    "menu nesting exceeds the maximum depth of {MAX_MENU_DEPTH}"
                )));
            }
            cur = parent.parent_client_id.as_deref();
        }
    }

    // Custom URLs must pass the scheme allow-list (reject before any write).
    for n in items {
        if let LinkTarget::Custom { url } = &n.target {
            sanitize_href(url)?;
        }
    }

    Ok(())
}

/// Order the flat forest parents-before-children (a stable topological sort that
/// preserves payload order within each ready wave). The forest is pre-validated
/// (acyclic, all parents present), so this always terminates; the no-progress guard
/// is defensive only.
pub(super) fn topo_order(items: &[MenuItemNode]) -> Result<Vec<&MenuItemNode>, AdminError> {
    let mut out: Vec<&MenuItemNode> = Vec::with_capacity(items.len());
    let mut placed: HashSet<&str> = HashSet::new();
    let mut remaining: Vec<&MenuItemNode> = items.iter().collect();
    while !remaining.is_empty() {
        let before = remaining.len();
        remaining.retain(|n| {
            let ready = match n.parent_client_id.as_deref() {
                None => true,
                Some(pc) => placed.contains(pc),
            };
            if ready {
                out.push(*n);
                placed.insert(n.client_id.as_str());
            }
            !ready
        });
        if remaining.len() == before {
            return Err(internal(
                "menu forest could not be ordered (unexpected cycle)",
            ));
        }
    }
    Ok(out)
}

/// Assign each node its ordinal within its `parent_client_id` sibling group, in
/// payload order (contiguous `0..n` per group).
pub(super) fn sibling_ordinals(items: &[MenuItemNode]) -> HashMap<String, i32> {
    let mut counters: HashMap<Option<&str>, i32> = HashMap::new();
    let mut out: HashMap<String, i32> = HashMap::with_capacity(items.len());
    for n in items {
        let counter = counters.entry(n.parent_client_id.as_deref()).or_insert(0);
        out.insert(n.client_id.clone(), *counter);
        *counter += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(client_id: &str, parent: Option<&str>) -> MenuItemNode {
        MenuItemNode {
            id: None,
            client_id: client_id.to_owned(),
            parent_client_id: parent.map(str::to_owned),
            label: client_id.to_owned(),
            target: LinkTarget::Custom {
                url: "/".to_owned(),
            },
            new_tab: false,
            resolved: None,
        }
    }

    #[test]
    fn validate_forest_accepts_a_bounded_tree() {
        let items = vec![node("a", None), node("b", Some("a")), node("c", Some("b"))];
        assert!(validate_forest(&items).is_ok());
    }

    #[test]
    fn validate_forest_rejects_dupes_cycles_and_missing_parents() {
        // duplicate client_id
        assert!(validate_forest(&[node("a", None), node("a", None)]).is_err());
        // missing parent
        assert!(validate_forest(&[node("a", Some("ghost"))]).is_err());
        // self-parent (a cycle of length 1)
        assert!(validate_forest(&[node("a", Some("a"))]).is_err());
        // two-node cycle
        assert!(validate_forest(&[node("a", Some("b")), node("b", Some("a"))]).is_err());
    }

    #[test]
    fn validate_forest_enforces_depth() {
        // A chain deeper than MAX_MENU_DEPTH is rejected.
        let mut items = vec![node("n0", None)];
        for i in 1..=MAX_MENU_DEPTH + 1 {
            items.push(node(&format!("n{i}"), Some(&format!("n{}", i - 1))));
        }
        assert!(validate_forest(&items).is_err());
    }

    #[test]
    fn validate_forest_rejects_a_bad_custom_url() {
        let mut bad = node("a", None);
        bad.target = LinkTarget::Custom {
            url: "javascript:alert(1)".to_owned(),
        };
        assert!(validate_forest(&[bad]).is_err());
    }

    #[test]
    fn topo_order_places_parents_first() {
        // Deliberately out of order in the payload.
        let items = vec![node("c", Some("b")), node("a", None), node("b", Some("a"))];
        let Ok(ordered) = topo_order(&items) else {
            panic!("an acyclic forest must order");
        };
        let seq: Vec<&str> = ordered.iter().map(|n| n.client_id.as_str()).collect();
        assert!(seq.iter().position(|&x| x == "a") < seq.iter().position(|&x| x == "b"));
        assert!(seq.iter().position(|&x| x == "b") < seq.iter().position(|&x| x == "c"));
    }

    #[test]
    fn sibling_ordinals_are_contiguous_per_group() {
        let items = vec![
            node("a", None),
            node("b", None),
            node("a1", Some("a")),
            node("a2", Some("a")),
        ];
        let ord = sibling_ordinals(&items);
        assert_eq!(ord["a"], 0);
        assert_eq!(ord["b"], 1);
        assert_eq!(ord["a1"], 0);
        assert_eq!(ord["a2"], 1);
    }
}
