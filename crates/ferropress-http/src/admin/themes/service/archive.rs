//! Themes as zip archives (`docs/design/theme-editing.md`, section 9, P3; the surface doc's
//! sections 7 and 8.1): importing an archive as a new store-owned theme, and the export's
//! files form as a zip. The admin routes and MCP's `import_theme` and
//! `export_theme_changes` (with `format: "zip"`) share these entries.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use ferropress_serve::themes::gate::Severity;
use ferropress_serve::themes::stored::{At, ZipExport, ZipScope};

use super::super::wire::{ImportedDto, ZipExportDto};
use super::export::export_state;
use super::{Refuse, StateRef, editor, gate_site, rev, stored, token_names};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// Import `archive`, a zip of a theme folder, as a new store-owned theme whose revision 1
/// has source `import` (`import_theme`). The whole gate runs first; the id is the one the
/// archive's `theme.toml` declares, and must be free. A hostile or unreadable archive is a
/// 400 on field `archive` whose `problems` name each path; a failed gate a 400 with the
/// gate's problems; a taken id a 400 on field `theme.toml`. `message` is revision 1's.
pub async fn import(
    state: &AppState,
    who: &AuthedUser,
    archive: Vec<u8>,
    message: &str,
) -> Result<ImportedDto, AdminError> {
    let editor = editor(who)?;
    let site = gate_site(state).await?;
    let local = state.local_themes.current();
    let imported = stored(state)
        .import(&editor, archive, message, &local, &site)
        .await
        .refused()?;
    let names = token_names(state, imported.revision.token()).await?;
    Ok(ImportedDto {
        id: imported.state.theme_id.clone(),
        name: imported.state.name.clone(),
        revision: rev(&imported.revision, &names),
        warnings: imported
            .report
            .issues()
            .filter(|(_, issue)| issue.severity == Severity::Warning)
            .map(|(_, issue)| issue.clone())
            .collect(),
        folder: imported.folder,
        ignored: imported.ignored,
    })
}

/// Theme `theme_id`'s tree as of `from` (default `live`; `draft` or a revision number;
/// `base` refused on `from`) as a zip archive of `scope` (default `changes`; or `theme`,
/// every file), refused on field `scope` when it is neither.
pub async fn export_zip(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    from: Option<&str>,
    scope: Option<&str>,
) -> Result<ZipExport, AdminError> {
    editor(who)?;
    let at = match from {
        Some(raw) => export_state(StateRef::parse(raw, "from")?)?,
        None => At::Live,
    };
    let scope = parse_scope(scope)?;
    stored(state)
        .export_zip(theme_id, at, scope)
        .await
        .refused()
}

/// `scope` as a [`ZipScope`], `changes` when absent.
pub fn parse_scope(scope: Option<&str>) -> Result<ZipScope, AdminError> {
    match scope.map(str::trim) {
        None => Ok(ZipScope::Changes),
        Some(raw) => ZipScope::parse(raw).ok_or_else(|| {
            AdminError::BadRequest(format!(
                "scope {raw:?} is not offered: use changes (the files changed against the \
                 base) or theme (every file)"
            ))
            .on_field("scope")
        }),
    }
}

/// A zip export as MCP answers it: the archive base64, with what it holds.
pub fn zip_dto(export: ZipExport) -> ZipExportDto {
    ZipExportDto {
        from: match export.from {
            At::Live => "live",
            At::Draft => "draft",
            At::Revision(_) => "revision",
        },
        scope: export.scope.as_str(),
        theme: export.theme_id,
        revision: export.revision,
        base_hash: export.base_hash,
        tree_hash: export.tree_hash,
        paths: export.paths,
        deleted: export.deleted,
        zip_base64: STANDARD.encode(export.bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_defaults_to_changes_and_refuses_anything_else_on_its_field() {
        assert_eq!(parse_scope(None).unwrap(), ZipScope::Changes);
        assert_eq!(parse_scope(Some(" theme ")).unwrap(), ZipScope::Theme);
        let (field, _, error) = parse_scope(Some("all")).unwrap_err().into_parts();
        assert_eq!(field.as_deref(), Some("scope"));
        assert!(matches!(error, AdminError::BadRequest(_)));
    }
}
