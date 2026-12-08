//! Exporting a theme's changes for git (`docs/design/theme-editing-surface.md`, section
//! 8.1): the one entry the admin's patch download and MCP's `export_theme_changes` share,
//! over [`StoredThemes::export`](ferropress_serve::themes::stored::StoredThemes::export).

use ferropress_serve::themes::stored::{At, ExportedFile, ThemeExport};

use super::super::wire::{ExportDto, ExportedFileDto};
use super::encoding::encode_content;
use super::{Refuse, StateRef, editor, stored};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// What theme `theme_id`'s tree as of `from` (default `live`; a revision number, or
/// `draft`) changed against the file base it sits on: the patch, the changed files and the
/// base hash it applies to. `base` is refused on field `from`: it is what an export is
/// made against, never what it exports.
pub async fn export(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    from: Option<&str>,
) -> Result<ExportDto, AdminError> {
    editor(who)?;
    let at = match from {
        Some(raw) => export_state(StateRef::parse(raw, "from")?)?,
        None => At::Live,
    };
    let export = stored(state).export(theme_id, at).await.refused()?;
    Ok(export_dto(export))
}

/// The tree an export reads for `state`.
pub(super) fn export_state(state: StateRef) -> Result<At, AdminError> {
    match state {
        StateRef::Live => Ok(At::Live),
        StateRef::Draft => Ok(At::Draft),
        StateRef::Revision(n) => Ok(At::Revision(n)),
        StateRef::Base => Err(AdminError::BadRequest(
            "an export is a state's changes against its base, so the base has nothing to \
             export: name live, draft or a revision number"
                .to_owned(),
        )
        .on_field("from")),
    }
}

fn export_dto(export: ThemeExport) -> ExportDto {
    ExportDto {
        from: match export.from {
            At::Live => "live",
            At::Draft => "draft",
            At::Revision(_) => "revision",
        },
        theme: export.theme_id,
        revision: export.revision,
        base_hash: export.base_hash,
        tree_hash: export.tree_hash,
        patch: export.patch,
        files: export.files.into_iter().map(file_dto).collect(),
    }
}

/// A changed file: its size, and a text file's content as is ([`encode_content`]). A binary
/// file (an image, a font, or bytes that are not UTF-8) carries none, as the patch holds it
/// whole ([`ExportedFileDto`]).
fn file_dto(file: ExportedFile) -> ExportedFileDto {
    let size = file.content.as_ref().map(|bytes| bytes.len() as u64);
    let (encoding, content) = match file.content {
        Some(bytes) if !file.binary => {
            let (encoding, content) = encode_content(bytes, false);
            (Some(encoding), Some(content))
        }
        _ => (None, None),
    };
    ExportedFileDto {
        path: file.path,
        status: file.status.as_str(),
        binary: file.binary,
        size,
        encoding,
        content,
    }
}

#[cfg(test)]
mod tests {
    use ferropress_serve::themes::stored::FileStatus;

    use super::*;

    #[test]
    fn the_base_is_refused_on_from_and_every_tree_is_exported() {
        let (field, _, error) = export_state(StateRef::Base).unwrap_err().into_parts();
        assert_eq!(field.as_deref(), Some("from"));
        assert!(matches!(error, AdminError::BadRequest(_)));
        assert_eq!(export_state(StateRef::Live).unwrap(), At::Live);
        assert_eq!(export_state(StateRef::Draft).unwrap(), At::Draft);
        assert_eq!(
            export_state(StateRef::Revision(3)).unwrap(),
            At::Revision(3)
        );
    }

    /// Fails while a binary file's content is sent base64 beside its binary patch.
    #[test]
    fn text_is_utf8_and_a_binary_or_a_deletion_has_no_content() {
        let file = |path: &str, status, content: Option<&[u8]>| ExportedFile {
            path: path.to_owned(),
            status,
            content: content.map(<[u8]>::to_vec),
            binary: path.ends_with(".png"),
        };
        let text = file_dto(file("a.css", FileStatus::Added, Some(b"body{}")));
        assert_eq!(
            (text.status, text.binary, text.size),
            ("added", false, Some(6))
        );
        assert_eq!(
            (text.encoding, text.content.as_deref()),
            (Some("utf8"), Some("body{}"))
        );
        let binary = file_dto(file("a.png", FileStatus::Modified, Some(&[0xff, 0x00])));
        assert_eq!(
            (binary.status, binary.binary, binary.size),
            ("modified", true, Some(2))
        );
        assert_eq!((binary.encoding, binary.content), (None, None));
        let gone = file_dto(file("old.html", FileStatus::Deleted, None));
        assert_eq!(
            (gone.status, gone.size, gone.encoding, gone.content),
            ("deleted", None, None, None)
        );
    }
}
