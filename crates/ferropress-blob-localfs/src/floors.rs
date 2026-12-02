//! Prefix floors: the per-subtree metadata that lets the adapter invalidate a subtree
//! without touching its cells.
//!
//! Each prefix carries two floors:
//!
//!   * a **hide** floor, set by `invalidate_prefix`: a cell below the hide floor covering
//!     it reads as absent, and a write below it is refused. Invalidating a subtree is
//!     therefore one floor write, however many cells the subtree holds;
//!   * a **refuse** floor, set by `compact_tombstones`: a write below it is refused, but
//!     cells below it stay readable. It stands in for the tombstones compaction removed,
//!     without hiding the live cells beside them.
//!
//! The floor covering a key is the highest floor of that kind on any prefix containing it
//! (segment-aligned); the refuse floor covering a key is never below its hide floor.
//!
//! Floors live in `<root>/.ferropress-blob/floors`, one line per prefix
//! (`<hide as 32 hex digits> <refuse as 32 hex digits> <prefix as hex>`), replaced whole
//! and durably (see `fsio`) while holding `<root>/.ferropress-blob/floors.lock`. Readers
//! take no lock: the file is only ever replaced by a rename, so a reader sees one whole
//! version of it. Floors only rise. Their number is bounded by the distinct prefixes ever
//! invalidated or compacted, a small fixed set for the serve cache, and a floor dominated
//! by a new floor on an ancestor is dropped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::ports::CellVersion;

use crate::fsio::{self, read_file, write_atomic};

/// The reserved top-level directory holding the floors and the locks. `resolve` rejects
/// any key that starts with it, so no blob can ever collide with it.
pub(crate) const META_DIR: &str = ".ferropress-blob";
const FLOORS_FILE: &str = "floors";
const FLOORS_LOCK: &str = "floors.lock";

/// The two floors on one prefix (module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Pair {
    hide: CellVersion,
    refuse: CellVersion,
}

/// The floors set on prefixes, keyed by normalized prefix (`a/b`, no trailing slash).
#[derive(Debug, Default)]
pub(crate) struct Floors(BTreeMap<String, Pair>);

impl Floors {
    fn path(root: &Path) -> PathBuf {
        root.join(META_DIR).join(FLOORS_FILE)
    }

    /// The current floors, read without a lock (module docs).
    pub(crate) fn load(root: &Path) -> CoreResult<Self> {
        let Some(bytes) = read_file(&Self::path(root))? else {
            return Ok(Self::default());
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| CoreError::Store("blob floors file is not UTF-8".into()))?;
        let mut floors = BTreeMap::new();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let parsed = (|| {
                let mut parts = line.splitn(3, ' ');
                let hide = u128::from_str_radix(parts.next()?, 16).ok()?;
                let refuse = u128::from_str_radix(parts.next()?, 16).ok()?;
                let prefix = unhex(parts.next()?)?;
                Some((
                    prefix,
                    Pair {
                        hide: CellVersion(hide),
                        refuse: CellVersion(refuse),
                    },
                ))
            })();
            let Some((prefix, pair)) = parsed else {
                return Err(CoreError::Store(format!(
                    "malformed blob floor line {line:?}"
                )));
            };
            floors.insert(prefix, pair);
        }
        Ok(Self(floors))
    }

    fn save(&self, root: &Path) -> CoreResult<()> {
        let mut text = String::new();
        for (prefix, pair) in &self.0 {
            text.push_str(&format!(
                "{:032x} {:032x} {}\n",
                pair.hide.0,
                pair.refuse.0,
                hex(prefix)
            ));
        }
        write_atomic(&Self::path(root), text.as_bytes())
    }

    /// Load the floors, let `op` change them, and save the result, all holding the floors
    /// lock so concurrent updates (from any process) never lose one another's floors.
    pub(crate) fn update<T>(root: &Path, op: impl FnOnce(&mut Self) -> T) -> CoreResult<T> {
        fsio::locked(&root.join(META_DIR).join(FLOORS_LOCK), || {
            let mut floors = Self::load(root)?;
            let out = op(&mut floors);
            floors.save(root)?;
            Ok(out)
        })
    }

    fn covering_pairs<'a>(&'a self, key: &'a str) -> impl Iterator<Item = Pair> + 'a {
        self.0
            .iter()
            .filter(move |(prefix, _)| contains(prefix, key))
            .map(|(_, pair)| *pair)
    }

    /// The hide floor covering `key`: cells below it read as absent.
    pub(crate) fn hide_covering(&self, key: &str) -> CellVersion {
        self.covering_pairs(key)
            .map(|p| p.hide)
            .max()
            .unwrap_or_default()
    }

    /// The refuse floor covering `key`: writes below it are refused. Never below
    /// [`hide_covering`](Self::hide_covering).
    pub(crate) fn refuse_covering(&self, key: &str) -> CellVersion {
        self.covering_pairs(key)
            .map(|p| p.hide.max(p.refuse))
            .max()
            .unwrap_or_default()
    }

    /// The highest floor of either kind on `prefix`, on a prefix covering it, or on a
    /// prefix inside it.
    pub(crate) fn highest_around(&self, prefix: &str) -> CellVersion {
        self.0
            .iter()
            .filter(|(p, _)| contains(p, prefix) || contains(prefix, p))
            .map(|(_, pair)| pair.hide.max(pair.refuse))
            .max()
            .unwrap_or_default()
    }

    /// Raise the hide floor on `prefix` to at least `version`, dropping the floors inside
    /// it that it now dominates. Returns the hide floor set on `prefix`.
    pub(crate) fn raise_hide(&mut self, prefix: &str, version: CellVersion) -> CellVersion {
        let mut pair = self.0.get(prefix).copied().unwrap_or_default();
        pair.hide = pair.hide.max(version);
        let floor = pair.hide;
        self.0.retain(|p, v| {
            p.as_str() == prefix || !contains(prefix, p) || v.hide.max(v.refuse) > floor
        });
        self.0.insert(prefix.to_owned(), pair);
        floor
    }

    /// Raise the refuse floor on `prefix` to at least `version`, dropping the pure refuse
    /// floors inside it that it now dominates (a hide floor inside is never dropped by a
    /// refuse floor: it hides cells, which a refuse floor does not).
    pub(crate) fn raise_refuse(&mut self, prefix: &str, version: CellVersion) {
        let mut pair = self.0.get(prefix).copied().unwrap_or_default();
        pair.refuse = pair.refuse.max(version);
        let floor = pair.refuse;
        self.0.retain(|p, v| {
            p.as_str() == prefix
                || !contains(prefix, p)
                || v.hide > CellVersion::ZERO
                || v.refuse > floor
        });
        self.0.insert(prefix.to_owned(), pair);
    }
}

/// Whether the segment-aligned subtree `prefix` contains `key`.
pub(crate) fn contains(prefix: &str, key: &str) -> bool {
    key == prefix
        || key
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<String> {
    let bytes = s
        .as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [hi, lo] => u8::from_str_radix(std::str::from_utf8(&[*hi, *lo]).ok()?, 16).ok(),
            _ => None,
        })
        .collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_contains_itself_and_its_subtree_only() {
        assert!(contains("a/b", "a/b"));
        assert!(contains("a/b", "a/b/c"));
        assert!(!contains("a/b", "a/bc"));
        assert!(!contains("a/b", "a"));
    }

    #[test]
    fn prefixes_round_trip_through_hex_whatever_they_hold() {
        let odd = "a b/new\nline/é";
        assert_eq!(unhex(&hex(odd)).as_deref(), Some(odd));
        assert_eq!(unhex("abc"), None);
    }

    #[test]
    fn raising_a_hide_floor_drops_the_floors_it_dominates() {
        let mut floors = Floors::default();
        floors.raise_hide("a/b/c", CellVersion(5));
        floors.raise_hide("a/b/d", CellVersion(50));
        assert_eq!(floors.raise_hide("a/b", CellVersion(10)), CellVersion(10));
        assert!(!floors.0.contains_key("a/b/c"), "dominated floor dropped");
        assert_eq!(floors.hide_covering("a/b/d/x"), CellVersion(50));
        assert_eq!(floors.hide_covering("a/b/c/x"), CellVersion(10));
        assert_eq!(floors.hide_covering("a/bc"), CellVersion::ZERO);
        assert_eq!(
            floors.raise_hide("a/b", CellVersion(3)),
            CellVersion(10),
            "never lowers"
        );
    }

    #[test]
    fn a_refuse_floor_refuses_without_hiding_and_keeps_hide_floors_inside() {
        let mut floors = Floors::default();
        floors.raise_hide("a/b", CellVersion(4));
        floors.raise_refuse("a", CellVersion(9));
        assert_eq!(floors.hide_covering("a/b/x"), CellVersion(4));
        assert_eq!(floors.hide_covering("a/c"), CellVersion::ZERO);
        assert_eq!(floors.refuse_covering("a/c"), CellVersion(9));
        assert_eq!(floors.highest_around("a/b"), CellVersion(9));
        floors.raise_hide("a", CellVersion(2));
        assert_eq!(
            floors.refuse_covering("a/c"),
            CellVersion(9),
            "a hide raise never lowers the refuse floor"
        );
    }

    #[test]
    fn floors_survive_a_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        Floors::update(dir.path(), |f| {
            f.raise_hide("p/q", CellVersion(7));
            f.raise_refuse("p", CellVersion(u128::MAX));
        })
        .unwrap();
        let loaded = Floors::load(dir.path()).unwrap();
        assert_eq!(loaded.hide_covering("p/q/r"), CellVersion(7));
        assert_eq!(loaded.refuse_covering("p/z"), CellVersion(u128::MAX));
    }
}
