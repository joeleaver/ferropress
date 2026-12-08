//! The built-in theme's files, read-only (`docs/design/theme-editing.md`, sections 3.2 and
//! 3.7): the built-in is never stored and has no revisions, draft or base, and it is edited
//! only by forking it. But its files can be read, as the folder a fork of it starts from
//! ([`builtin_files`]: its templates and a generated `theme.toml`), so the admin's "View
//! files" and MCP's `list_theme_files` / `read_theme_file` show exactly what a fork copies.
//!
//! This applies while no stored lineage has the built-in's id: a theme folder that declares
//! that id is a file theme like any other, with its own revisions, and is read as one.

use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::builtin_files::builtin_files;
use ferropress_serve::themes::files::ThemeFiles;
use ferropress_serve::themes::stored::{FileAt, StoredThemes, TreeEntry};

use super::{Refuse, StateRef};
use crate::admin::AdminError;

/// The built-in's files, when `theme_id` is the built-in with no stored lineage of its id;
/// `None` for any other theme. Only `live` (what this Ferropress serves) names its files:
/// any other state is refused, as the built-in has none.
pub(super) async fn builtin_tree(
    stored: &StoredThemes,
    theme_id: &str,
    from: StateRef,
) -> Result<Option<ThemeFiles>, AdminError> {
    if theme_id != DEFAULT_THEME || stored.state(theme_id).await.refused()?.is_some() {
        return Ok(None);
    }
    match from {
        StateRef::Live => Ok(Some(builtin_files())),
        _ => Err(AdminError::NotFoundBecause(format!(
            "the built-in theme {theme_id} has no stored revisions, draft or base: only its \
             live files can be read (from=live); fork it to edit a copy"
        ))),
    }
}

/// File `path` of the built-in's `files`, as a stored read answers it.
pub(super) fn builtin_file(files: &ThemeFiles, path: &str) -> Result<FileAt, AdminError> {
    let bytes = files.get(path).ok_or_else(|| {
        AdminError::NotFoundBecause(format!(
            "{path} is not in the built-in theme {DEFAULT_THEME}"
        ))
    })?;
    let entry = TreeEntry::of(bytes);
    Ok(FileAt {
        path: path.to_owned(),
        sha256: entry.sha256,
        size: entry.size,
        bytes: bytes.to_vec(),
    })
}
