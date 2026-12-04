//! A theme tree as the records hold it: `path → (sha256, size)`
//! (`docs/design/theme-editing.md`, section 2.1), its tree hash, and the change lists a
//! revision records against its parent.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value as Json, json};
use sha2::{Digest, Sha256};

use super::error::{Result, StoredThemeError};
use crate::themes::files::ThemeFiles;

/// One file of a tree: the SHA-256 of its bytes (lowercase hex, which is also its blob's
/// name) and its size in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub sha256: String,
    pub size: u64,
}

impl TreeEntry {
    /// The entry for `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self {
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
        }
    }
}

/// A theme tree: every path the loader reads, each with its entry. Paths sort, so a tree's
/// order (and its hash) never depends on how it was built.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    files: BTreeMap<String, TreeEntry>,
}

impl Tree {
    /// The empty tree.
    pub fn new() -> Self {
        Self::default()
    }

    /// The tree of a file map (a folder, or a tree rebuilt from blobs).
    pub fn of_files(files: &ThemeFiles) -> Self {
        let files = files
            .paths()
            .map(|path| {
                let bytes = files.get(path).expect("a listed path is in the tree");
                (path.to_owned(), TreeEntry::of(bytes))
            })
            .collect();
        Self { files }
    }

    /// The entry at `path`.
    pub fn get(&self, path: &str) -> Option<&TreeEntry> {
        self.files.get(path)
    }

    /// Every `(path, entry)`, in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &TreeEntry)> {
        self.files.iter().map(|(p, e)| (p.as_str(), e))
    }

    /// How many files the tree holds.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the tree holds no file.
    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Set `path` to `entry`.
    pub fn insert(&mut self, path: String, entry: TreeEntry) {
        self.files.insert(path, entry);
    }

    /// Remove `path`, returning its entry if it was there.
    pub fn remove(&mut self, path: &str) -> Option<TreeEntry> {
        self.files.remove(path)
    }

    /// The distinct blobs the tree names. A row's reference to a blob counts once however
    /// many of its paths hold those bytes (section 11.8).
    pub fn blobs(&self) -> BTreeSet<&str> {
        self.files.values().map(|e| e.sha256.as_str()).collect()
    }

    /// The tree hash: SHA-256 over the sorted `(path, sha256)` pairs, each path prefixed with
    /// its length, the scheme `ThemeAssets` uses for the asset version (section 2.1), as
    /// lowercase hex.
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        for (path, entry) in &self.files {
            h.update((path.len() as u64).to_le_bytes());
            h.update(path.as_bytes());
            h.update(decode_hex(&entry.sha256).expect("tree entries hold valid SHA-256 hex"));
        }
        hex(&h.finalize())
    }

    /// What changed from `parent` to this tree.
    pub fn changes_from(&self, parent: &Tree) -> Changes {
        let mut changes = Changes::default();
        for (path, entry) in &self.files {
            match parent.files.get(path) {
                None => changes.added.push(path.clone()),
                Some(old) if old.sha256 != entry.sha256 => changes.modified.push(path.clone()),
                Some(_) => {}
            }
        }
        changes.deleted = parent
            .files
            .keys()
            .filter(|p| !self.files.contains_key(*p))
            .cloned()
            .collect();
        changes
    }

    /// The record's JSON: `{ "<path>": { "sha256": "<hex>", "size": <bytes> } }`.
    pub fn to_json(&self) -> Json {
        let map: Map<String, Json> = self
            .files
            .iter()
            .map(|(p, e)| (p.clone(), json!({ "sha256": e.sha256, "size": e.size })))
            .collect();
        Json::Object(map)
    }

    /// Read a record's tree, refusing a malformed one (a row this service did not write).
    pub fn from_json(value: &Json) -> Result<Self> {
        let bad = |why: &str| StoredThemeError::corrupt(format!("malformed stored tree: {why}"));
        let Json::Object(map) = value else {
            return Err(bad("not an object"));
        };
        let mut files = BTreeMap::new();
        for (path, entry) in map {
            let sha256 = entry
                .get("sha256")
                .and_then(Json::as_str)
                .filter(|s| decode_hex(s).is_some())
                .ok_or_else(|| bad(&format!("{path:?} has no valid sha256")))?;
            let size = entry
                .get("size")
                .and_then(Json::as_u64)
                .ok_or_else(|| bad(&format!("{path:?} has no size")))?;
            files.insert(
                path.clone(),
                TreeEntry {
                    sha256: sha256.to_owned(),
                    size,
                },
            );
        }
        Ok(Self { files })
    }
}

/// What a revision changed against its parent, computed once at publish (section 11.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
}

impl Changes {
    /// Every path the change touched, sorted.
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = [&self.added, &self.modified, &self.deleted]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        paths.sort();
        paths
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.modified.is_empty() && self.deleted.is_empty()
    }

    /// The record's JSON: `{ "added": [path], "modified": [path], "deleted": [path] }`.
    pub fn to_json(&self) -> Json {
        json!({ "added": self.added, "modified": self.modified, "deleted": self.deleted })
    }

    /// Read a record's change lists.
    pub fn from_json(value: &Json) -> Result<Self> {
        let list = |key: &str| -> Result<Vec<String>> {
            value
                .get(key)
                .and_then(Json::as_array)
                .and_then(|a| a.iter().map(|p| p.as_str().map(str::to_owned)).collect())
                .ok_or_else(|| {
                    StoredThemeError::corrupt(format!("malformed stored changes: no {key} list"))
                })
        };
        Ok(Self {
            added: list("added")?,
            modified: list("modified")?,
            deleted: list("deleted")?,
        })
    }
}

/// The SHA-256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The 32 bytes of a lowercase-hex SHA-256, or `None` if `s` is not one.
fn decode_hex(s: &str) -> Option<[u8; 32]> {
    let digits = s.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (i, pair) in digits.as_chunks::<2>().0.iter().enumerate() {
        out[i] = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(out)
}
