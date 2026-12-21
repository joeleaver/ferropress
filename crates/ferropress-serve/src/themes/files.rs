//! A theme as a **file map**: the one input the theme loader takes.
//!
//! A [`ThemeFiles`] is a theme tree (`docs/design/theme-editing.md`, section 2.1) held in
//! memory: `path → bytes` for `theme.toml`, the template files, and every file under
//! `assets/`. Where the bytes came from does not matter to the loader. A folder on disk is one
//! source ([`ThemeFiles::read_dir`]); a stored theme revision, rebuilt from its blobs, is
//! another ([`ThemeFiles::new`]). Both go through the same validating
//! [`load_theme`](super::load::load_theme), so there is one loader, not two.
//!
//! **What a tree may hold.** Exactly what the loader reads, and nothing else: `theme.toml`, the
//! fixed template names, at most [`MAX_PAGE_TEMPLATES`] page template files `page-<name>.html`
//! besides `page-wide.html` (see [`crate::page_templates`]; the loader then requires each to be
//! declared in `theme.toml`), and `assets/<path>` where `<path>` is a valid asset path
//! ([`valid_asset_path`]), each at most [`MAX_PATH_BYTES`] long. Anything else is refused
//! with an error naming the path, so a map built from untrusted input (an upload, a store
//! row) can never smuggle in a path that escapes
//! the theme root (`../x`, `/etc/x`, `assets/../theme.toml`) or a file the loader would
//! silently ignore. A folder may hold more (a README, a `.git`); reading it takes only the tree.

use std::collections::BTreeMap;
use std::path::Path;

use super::assets::{ASSETS_DIR, read_assets_dir, valid_asset_path};
use crate::page_templates::{MAX_PAGE_TEMPLATES, WIDE_NAME, name_of_file};
use crate::templates::{
    BASE_TEMPLATE, FORM_RESULT_TEMPLATE, HOME_TEMPLATE, NOT_FOUND_TEMPLATE, PAGE_WIDE_TEMPLATE,
    SEARCH_TEMPLATE, SINGLE_TEMPLATE,
};

/// The theme manifest's path in a tree.
pub const MANIFEST: &str = "theme.toml";

/// The fixed non-asset files a tree may hold: the manifest and the template slots. A tree may
/// also hold declared page templates ([`is_page_template_file`]); [`MAX_TEXT_FILES`] bounds
/// the two together.
pub const TREE_FILES: [&str; 8] = [
    MANIFEST,
    BASE_TEMPLATE,
    SINGLE_TEMPLATE,
    HOME_TEMPLATE,
    PAGE_WIDE_TEMPLATE,
    NOT_FOUND_TEMPLATE,
    FORM_RESULT_TEMPLATE,
    SEARCH_TEMPLATE,
];

/// The most non-asset files a tree may hold: the fixed [`TREE_FILES`] and up to
/// [`MAX_PAGE_TEMPLATES`] declared page templates.
pub const MAX_TEXT_FILES: usize = TREE_FILES.len() + MAX_PAGE_TEMPLATES;

/// Whether `path` is a page template file a theme may declare: `page-<name>.html` at the
/// tree's top with a valid name, other than the fixed `page-wide.html`.
pub fn is_page_template_file(path: &str) -> bool {
    name_of_file(path).is_some_and(|name| name != WIDE_NAME)
}

/// Whether `path` is one of a tree's text files: the manifest, a fixed template, or a page
/// template file.
pub fn is_text_file(path: &str) -> bool {
    TREE_FILES.contains(&path) || is_page_template_file(path)
}

/// The longest path a tree may hold, in bytes (`assets/` included). A filesystem refuses a
/// single name over 255 bytes and some systems a whole path over 260, so no theme folder
/// needs more; the bound is what lets an archive of any admissible theme have a known
/// largest size (`archive::MAX_ARCHIVE_BYTES`).
pub const MAX_PATH_BYTES: usize = 512;

/// A theme tree in memory: every path is one the loader reads (see the module docs). Build it
/// with [`new`](Self::new) from any `path → bytes` map, or [`read_dir`](Self::read_dir) from a
/// folder, then hand it to the loader.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ThemeFiles {
    files: BTreeMap<String, Vec<u8>>,
}

impl ThemeFiles {
    /// A tree from `path → bytes`, refusing any path that is not part of a theme tree. The
    /// contents are not checked here (that `theme.toml` exists and parses, that templates are
    /// UTF-8 and compile, that asset caps hold): the loader does that, so a tree is validated
    /// the same way whatever its source.
    pub fn new(files: BTreeMap<String, Vec<u8>>) -> Result<Self, String> {
        for path in files.keys() {
            check_tree_path(path)?;
        }
        check_page_template_count(files.keys().map(String::as_str))?;
        Ok(Self { files })
    }

    /// Read the theme tree in `dir`: the manifest and templates that exist (page template
    /// files `page-<name>.html` included, whether `theme.toml` declares them or not, so the
    /// loader can refuse an undeclared one), and the admitted
    /// files under `assets/` (hidden files and symlinks leaving `assets/` are skipped and
    /// logged, as described in [`super::assets`]). An absent file is simply not in the tree
    /// (the loader reports a missing one); any other I/O error, or a broken asset cap, fails
    /// the read.
    pub fn read_dir(dir: &Path) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        for name in TREE_FILES {
            let path = dir.join(name);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    files.insert(name.to_owned(), bytes);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("reading {}: {e}", path.display())),
            }
        }
        for name in page_template_files(dir)? {
            let path = dir.join(&name);
            let bytes =
                std::fs::read(&path).map_err(|e| format!("reading {}: {e}", path.display()))?;
            files.insert(name, bytes);
        }
        check_page_template_count(files.keys().map(String::as_str))?;
        for (rel, bytes) in read_assets_dir(dir).map_err(|e| format!("loading assets: {e}"))? {
            files.insert(format!("{ASSETS_DIR}/{rel}"), bytes);
        }
        Ok(Self { files })
    }

    /// The bytes at `path`, if the tree holds it.
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// Every path in the tree, in order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The tree as its `path → bytes` map.
    pub fn into_map(self) -> BTreeMap<String, Vec<u8>> {
        self.files
    }
}

/// The page template files (`page-<name>.html`, other than `page-wide.html`) at the top of
/// `dir`, in name order. Only regular files count; a folder or a link of that name is no
/// template.
fn page_template_files(dir: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("reading {}: {e}", dir.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("reading {}: {e}", dir.display()))?;
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        if let Some(name) = entry.file_name().to_str()
            && is_file
            && is_page_template_file(name)
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Refuse a tree with more than [`MAX_PAGE_TEMPLATES`] page template files.
pub(crate) fn check_page_template_count<'a>(
    paths: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let count = paths.filter(|p| is_page_template_file(p)).count();
    if count > MAX_PAGE_TEMPLATES {
        return Err(format!(
            "the theme holds {count} page template files (page-<name>.html); a theme may \
             declare at most {MAX_PAGE_TEMPLATES}"
        ));
    }
    Ok(())
}

/// Paths and sizes only: a tree may hold 64 MiB of assets, which a log line must never dump.
impl std::fmt::Debug for ThemeFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.files.iter().map(|(path, bytes)| (path, bytes.len())))
            .finish()
    }
}

/// `Ok` when `path` belongs in a theme tree; otherwise an error that says why.
pub(crate) fn check_tree_path(path: &str) -> Result<(), String> {
    let escapes =
        path.starts_with('/') || path.contains('\\') || path.split('/').any(|c| c == "..");
    if escapes {
        return Err(format!("theme file path {path:?} escapes the theme root"));
    }
    if path.len() > MAX_PATH_BYTES {
        return Err(format!(
            "theme file path {path:?} is {} bytes long; a theme path may be at most \
             {MAX_PATH_BYTES}",
            path.len()
        ));
    }
    if is_text_file(path) {
        return Ok(());
    }
    match path
        .strip_prefix(ASSETS_DIR)
        .and_then(|p| p.strip_prefix('/'))
    {
        Some(rel) if valid_asset_path(rel) => Ok(()),
        Some(_) => Err(format!(
            "invalid asset path {path:?} (every component must be a visible, non-empty name)"
        )),
        None => Err(format!(
            "theme file path {path:?} is not part of a theme tree (expected {MANIFEST}, a \
             template ({}), a page template page-<name>.html (lowercase letters, digits and \
             single hyphens), or {ASSETS_DIR}/<path>)",
            TREE_FILES
                .iter()
                .filter(|f| **f != MANIFEST)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}
