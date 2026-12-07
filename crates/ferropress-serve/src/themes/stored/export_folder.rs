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
    /// Writing or removing a file failed. Files before it in path order were already
    /// written: the folder is part-way between its base and the export.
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
            Self::Io { path, error } => write!(f, "writing {}: {error}", path.display()),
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
        for file in &self.files {
            // Every stored path passed this check when it was written; a row this service
            // did not write must still never reach outside the folder.
            check_tree_path(&file.path).map_err(|why| FolderExportError::Unsafe {
                path: dir.join(&file.path),
                why,
            })?;
            refuse_symlinks(dir, &file.path)?;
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
            write_file(&dir.join(&file.path), bytes)?;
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
    std::fs::write(&temp, bytes).map_err(|e| io(&temp, e))?;
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        io(path, e)
    })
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
