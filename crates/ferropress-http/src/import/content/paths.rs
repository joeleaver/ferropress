//! Where each post and page will live on the new site, and the order they are written.
//!
//! Posts (`/slug`) and pages (`/parent/slug`) share one address space. WordPress keeps
//! its slugs unique when it publishes, but an export can still hold two items with one
//! address: drafts named from the same title, or items edited by hand. The later one
//! gets the next free `-2`, `-3`… suffix, as WordPress itself would give it.

use std::collections::{HashMap, HashSet};

use super::source::{Entry, Kind};
use crate::import::ledger::Hasher;

/// An entry whose slug was changed so its address is its own.
pub(super) struct Renamed {
    /// The entry's index.
    pub index: usize,
    /// The slug it had in the export.
    pub was: String,
}

/// Give every entry an address no earlier one (in write order) holds, and answer each
/// entry's path by its WordPress id, and the entries renamed. A renamed entry's
/// fingerprint takes in its new slug, so a later export without the clash (where it
/// would keep its own slug) reads as a change to it.
pub(super) fn settle_paths(entries: &mut [Entry<'_>]) -> (HashMap<u64, String>, Vec<Renamed>) {
    let pages: HashSet<u64> = entries
        .iter()
        .filter(|e| e.kind == Kind::Page)
        .map(|e| e.item.id)
        .collect();
    let mut paths: HashMap<u64, String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut renamed = Vec::new();
    for index in write_order(entries) {
        let e = &mut entries[index];
        // Parents are written first, so a page's parent page already has its path.
        // One that has none (a parent cycle) puts the page at the top level, as the
        // write does.
        let under = match e.kind {
            Kind::Page if e.item.parent != 0 && pages.contains(&e.item.parent) => {
                paths.get(&e.item.parent).cloned().unwrap_or_default()
            }
            _ => String::new(),
        };
        let base = e.slug.clone();
        let mut path = format!("{under}/{base}");
        let mut n = 1u32;
        while taken.contains(&path) {
            n += 1;
            e.slug = format!("{base}-{n}");
            path = format!("{under}/{}", e.slug);
        }
        if n > 1 {
            e.fingerprint = Hasher::new("renamed")
                .str(&e.fingerprint)
                .str(&e.slug)
                .finish();
            renamed.push(Renamed { index, was: base });
        }
        taken.insert(path.clone());
        paths.insert(e.item.id, path);
    }
    (paths, renamed)
}

/// Posts in export order, then pages parents first.
pub(super) fn write_order(entries: &[Entry<'_>]) -> Vec<usize> {
    let pages: HashMap<u64, u64> = entries
        .iter()
        .filter(|e| e.kind == Kind::Page)
        .map(|e| (e.item.id, e.item.parent))
        .collect();
    // Bounded by the page count, so a parent cycle ends.
    let depth = |e: &Entry<'_>| -> usize {
        let mut d = 0;
        let mut parent = e.item.parent;
        while parent != 0 && d < pages.len() {
            match pages.get(&parent) {
                Some(next) => {
                    d += 1;
                    parent = *next;
                }
                None => break,
            }
        }
        d
    };
    let mut order: Vec<(usize, usize, usize)> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            (
                usize::from(e.kind == Kind::Page),
                if e.kind == Kind::Page { depth(e) } else { 0 },
                i,
            )
        })
        .collect();
    order.sort();
    order.into_iter().map(|(_, _, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use ferropress_import::report::Subject;
    use ferropress_import::wxr::Item;

    use super::*;
    use crate::admin::publish_date::DateEdit;

    fn item(id: u64, parent: u64) -> Item {
        Item {
            id,
            parent,
            ..Item::default()
        }
    }

    fn entry<'a>(item: &'a Item, kind: Kind, slug: &str) -> Entry<'a> {
        Entry {
            item,
            kind,
            subject: Subject::new("post", Some(item.id), ""),
            status: "published",
            trashed: false,
            slug: slug.to_owned(),
            date: DateEdit::Keep,
            fingerprint: format!("f{}", item.id),
        }
    }

    #[test]
    fn a_later_item_at_a_taken_address_gets_the_next_suffix() {
        let items = [item(1, 0), item(2, 0), item(3, 0), item(4, 0), item(5, 4)];
        let mut entries = vec![
            entry(&items[0], Kind::Post, "notes"),
            entry(&items[1], Kind::Post, "notes"),
            // A page shares the posts' address space.
            entry(&items[2], Kind::Page, "notes"),
            entry(&items[3], Kind::Page, "about"),
            // Under another parent, the same slug is free.
            entry(&items[4], Kind::Page, "notes"),
        ];
        let (paths, renamed) = settle_paths(&mut entries);
        assert_eq!(paths[&1], "/notes");
        assert_eq!(paths[&2], "/notes-2");
        assert_eq!(paths[&3], "/notes-3");
        assert_eq!(paths[&5], "/about/notes");
        let was: Vec<(usize, &str)> = renamed.iter().map(|r| (r.index, r.was.as_str())).collect();
        assert_eq!(was, [(1, "notes"), (2, "notes")]);
        // Only a renamed entry's fingerprint moves.
        assert_eq!(entries[0].fingerprint, "f1");
        assert_ne!(entries[1].fingerprint, "f2");
    }

    #[test]
    fn parents_are_written_before_their_pages() {
        let items = [item(1, 2), item(2, 0), item(3, 0)];
        let entries = vec![
            entry(&items[0], Kind::Page, "child"),
            entry(&items[1], Kind::Page, "parent"),
            entry(&items[2], Kind::Post, "post"),
        ];
        assert_eq!(write_order(&entries), [2, 1, 0]);
    }
}
