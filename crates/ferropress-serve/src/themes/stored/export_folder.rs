//! Writing an export into a theme folder, and a folder's tree hash
//! (`docs/design/theme-editing-surface.md`, section 8.1: `theme export --into` and `theme
//! base-hash`).
//!
//! [`ThemeExport::write_into`] first checks that the folder's tree hash equals the export's
//! base and refuses otherwise, so it can never write old versions over newer files. Then it
//! removes the deleted files and writes the added and modified ones, each through a temporary
//! file renamed into place, and finally reads the folder back to check that it now hashes to
//! the exported tree.
//!
//! A folder's tree hash is the hash of the tree the theme loader reads from it
//! ([`ThemeFiles::read_dir`]), so files the loader ignores (a README, `.git`, hidden files)
//! never change it, and it equals the base hash the boot check records for the same folder.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use super::diff::FileStatus;
use super::export::ThemeExport;
use super::tree::Tree;
use crate::themes::files::{ThemeFiles, check_tree_path};

/// Why a folder could not be hashed or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderExportError {
    /// The path is not a folder (or does not exist).
    NotAFolder(PathBuf),
    /// The folder's theme tree could not be read.
    Unreadable { dir: PathBuf, error: String },
    /// The folder is not the export's base: nothing was written.
    BaseMismatch {
        dir: PathBuf,
        expected: String,
        found: String,
    },
    /// A path the export names is not a theme path, or goes through a symlink in the
    /// folder: nothing was written.
    Unsafe { path: PathBuf, why: String },
    /// Writing or removing a file failed. Files before it were already written: the folder
    /// is part-way between its base and the export, so it is no longer at the base and a
    /// retry is refused. Restore it (`git checkout -- <dir>`), then export again.
    Io { path: PathBuf, error: String },
    /// Every file was written, but the folder does not hash to the exported tree (another
    /// writer changed it meanwhile).
    Unverified { expected: String, found: String },
}

impl fmt::Display for FolderExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFolder(dir) => write!(f, "{} is not a folder", dir.display()),
            Self::Unreadable { dir, error } => {
                write!(f, "cannot read the theme in {}: {error}", dir.display())
            }
            Self::BaseMismatch {
                dir,
                expected,
                found,
            } => write!(
                f,
                "{} is not the export's base: its tree hash is {found}, the export is against \
                 {expected}; nothing was written (bring the folder to that base, or export a \
                 patch instead)",
                dir.display()
            ),
            Self::Unsafe { path, why } => {
                write!(f, "refusing to write {}: {why}", path.display())
            }
            Self::Io { path, error } => write!(
                f,
                "writing {}: {error}; the folder may be part-way written: restore it (for \
                 example `git checkout -- <folder>`) before exporting again",
                path.display()
            ),
            Self::Unverified { expected, found } => write!(
                f,
                "the folder hashes to {found} after the export, not the exported tree \
                 {expected}: something else changed it meanwhile"
            ),
        }
    }
}

impl std::error::Error for FolderExportError {}

/// The tree hash of the theme folder `dir` (module docs).
pub fn folder_hash(dir: &Path) -> Result<String, FolderExportError> {
    if !dir.is_dir() {
        return Err(FolderExportError::NotAFolder(dir.to_owned()));
    }
    let files = ThemeFiles::read_dir(dir).map_err(|error| FolderExportError::Unreadable {
        dir: dir.to_owned(),
        error,
    })?;
    Ok(Tree::of_files(&files).hash())
}

/// What [`ThemeExport::write_into`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrittenInto {
    /// The paths written (added or modified), in path order.
    pub written: Vec<String>,
    /// The paths removed, in path order.
    pub removed: Vec<String>,
}

impl ThemeExport {
    /// Write the export into the theme folder `dir` (module docs). An absent `dir` counts as
    /// an empty folder, so a store-owned theme's export (against the empty tree) creates it.
    pub fn write_into(&self, dir: &Path) -> Result<WrittenInto, FolderExportError> {
        let found = if dir.exists() {
            folder_hash(dir)?
        } else {
            Tree::new().hash()
        };
        if found != self.base_hash {
            return Err(FolderExportError::BaseMismatch {
                dir: dir.to_owned(),
                expected: self.base_hash.clone(),
                found,
            });
        }
        let deleted: BTreeSet<&str> = self
            .files
            .iter()
            .filter(|f| f.status == FileStatus::Deleted)
            .map(|f| f.path.as_str())
            .collect();
        for file in &self.files {
            // Every stored path passed this check when it was written; a row this service
            // did not write must still never reach outside the folder.
            check_tree_path(&file.path).map_err(|why| FolderExportError::Unsafe {
                path: dir.join(&file.path),
                why,
            })?;
            refuse_symlinks(dir, &file.path)?;
            if file.content.is_some() && folder_in_the_way(dir, &file.path, &deleted)? {
                return Err(FolderExportError::Unsafe {
                    path: dir.join(&file.path),
                    why: "a folder is in the way of the file".to_owned(),
                });
            }
        }
        let mut done = WrittenInto::default();
        // Deletions first: a file may be replaced by a folder of the same name.
        for file in self
            .files
            .iter()
            .filter(|f| f.status == FileStatus::Deleted)
        {
            let path = dir.join(&file.path);
            std::fs::remove_file(&path).map_err(|e| io(&path, e))?;
            remove_empty_parents(dir, &path)?;
            done.removed.push(file.path.clone());
        }
        for file in &self.files {
            let Some(bytes) = &file.content else { continue };
            let path = dir.join(&file.path);
            // `symlink_metadata`, not `is_dir`: a link put here since the checks is never
            // followed out of the folder (the rename then replaces the link itself).
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
                clear_empty_tree(&path)?;
            }
            write_file(&path, bytes)?;
            done.written.push(file.path.clone());
        }
        let after = folder_hash(dir)?;
        if after != self.tree_hash {
            return Err(FolderExportError::Unverified {
                expected: self.tree_hash.clone(),
                found: after,
            });
        }
        Ok(done)
    }
}

/// Refuse `rel` if `dir/rel` or any folder between it and `dir` is a symlink: a link inside
/// the theme folder must never carry a write out of it.
fn refuse_symlinks(dir: &Path, rel: &str) -> Result<(), FolderExportError> {
    let mut path = dir.to_owned();
    for component in rel.split('/') {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(FolderExportError::Unsafe {
                    path,
                    why: "the path goes through a symlink".to_owned(),
                });
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io(&path, e)),
        }
    }
    Ok(())
}

/// Whether a folder stands at `dir/rel` that the write pass cannot clear: one holding anything
/// but folders and files the export deletes (a hidden file, a link, a file it keeps), which
/// would make writing the file at `rel` fail part-way. A folder holding only those is
/// cleared before the file is written ([`clear_empty_tree`]); empty folders are no part of a
/// tree, so removing them (hidden ones too, such as an empty `.git`) changes no hash.
fn folder_in_the_way(
    dir: &Path,
    rel: &str,
    deleted: &BTreeSet<&str>,
) -> Result<bool, FolderExportError> {
    let path = dir.join(rel);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(io(&path, e)),
    }
    let mut pending = vec![(path, rel.to_owned())];
    while let Some((folder, rel)) = pending.pop() {
        for entry in std::fs::read_dir(&folder).map_err(|e| io(&folder, e))? {
            let entry = entry.map_err(|e| io(&folder, e))?;
            let kind = entry.file_type().map_err(|e| io(&entry.path(), e))?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                return Ok(true);
            };
            let child = format!("{rel}/{name}");
            if kind.is_dir() {
                pending.push((entry.path(), child));
            } else if !(kind.is_file() && deleted.contains(child.as_str())) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Remove the folder `path` and the folders under it, which hold no file by now (the
/// deletions ran and [`folder_in_the_way`] admitted nothing else).
fn clear_empty_tree(path: &Path) -> Result<(), FolderExportError> {
    for entry in std::fs::read_dir(path).map_err(|e| io(path, e))? {
        let entry = entry.map_err(|e| io(path, e))?;
        if entry
            .file_type()
            .map_err(|e| io(&entry.path(), e))?
            .is_dir()
        {
            clear_empty_tree(&entry.path())?;
        }
    }
    std::fs::remove_dir(path).map_err(|e| io(path, e))
}

/// Write `bytes` to `path` through a hidden temporary file beside it, renamed into place, so
/// a reader never sees half a file.
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), FolderExportError> {
    let parent = path.parent().expect("a theme file has a parent folder");
    std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    let name = path
        .file_name()
        .expect("a theme file has a name")
        .to_string_lossy();
    let temp = parent.join(format!(".{name}.ferropress-export"));
    let written = std::fs::write(&temp, bytes)
        .map_err(|e| io(&temp, e))
        .and_then(|()| std::fs::rename(&temp, path).map_err(|e| io(path, e)));
    if written.is_err() {
        // Best effort: the error being returned is the one that matters.
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Remove the folders between `dir` and the removed file `path` that are now empty.
fn remove_empty_parents(dir: &Path, path: &Path) -> Result<(), FolderExportError> {
    let mut current = path.parent();
    while let Some(folder) = current {
        if folder == dir {
            break;
        }
        let empty = std::fs::read_dir(folder)
            .map_err(|e| io(folder, e))?
            .next()
            .is_none();
        if !empty {
            break;
        }
        std::fs::remove_dir(folder).map_err(|e| io(folder, e))?;
        current = folder.parent();
    }
    Ok(())
}

fn io(path: &Path, error: std::io::Error) -> FolderExportError {
    FolderExportError::Io {
        path: path.to_owned(),
        error: error.to_string(),
    }
}
