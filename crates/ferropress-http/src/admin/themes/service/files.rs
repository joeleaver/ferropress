//! A theme's files as of a state: the list, each with its status against the base, and one
//! file's content.

use ferropress_serve::themes::gate::is_binary_asset;
use ferropress_serve::themes::stored::{At, FileAt, Side, Tree};

use super::super::wire::{FileContent, FileEntry, FileList};
use super::builtin::{builtin_file, builtin_tree};
use super::encoding::encode_content;
use super::{Refuse, StateRef, editor, side_alone, stored};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// The files of theme `theme_id` as of `from` (default `live`; `list_theme_files`), in path
/// order, each with its size, hash, kind and status against the file base that tree sits
/// on. Files the tree deleted from its base are listed too, as `deleted`, with the base's
/// size and hash; a draft's unresolved paths are `conflict`. The built-in theme, which is
/// never stored, lists the files a fork of it copies, each `unchanged` ([`builtin_tree`]).
pub async fn list_files(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    from: Option<&str>,
) -> Result<FileList, AdminError> {
    editor(who)?;
    let from = match from {
        Some(raw) => StateRef::parse(raw, "from")?,
        None => StateRef::Live,
    };
    let stored = stored(state);
    if let Some(files) = builtin_tree(&stored, theme_id, from).await? {
        // The built-in has no base: its files are as this Ferropress ships them.
        let tree = Tree::of_files(&files);
        return Ok(FileList {
            files: entries(&tree, &tree, &[]),
        });
    }
    let side = side_alone(&stored, theme_id, from).await?;
    let tree = stored.tree_of(theme_id, side).await.refused()?;
    let (base, conflicts) = match side {
        // The base itself: every file is unchanged.
        Side::BaseOf(_) => (tree.clone(), Vec::new()),
        Side::Tree(at) => {
            let base = stored.tree_of(theme_id, Side::BaseOf(at)).await.refused()?;
            let conflicts = match at {
                At::Draft => match stored.draft(theme_id).await.refused()? {
                    Some(draft) => super::draft::conflict_paths(&draft)?,
                    None => Vec::new(),
                },
                _ => Vec::new(),
            };
            (base, conflicts)
        }
    };
    Ok(FileList {
        files: entries(&tree, &base, &conflicts),
    })
}

/// Every path of `tree`, and every path `base` has that `tree` lacks, with its status.
fn entries(tree: &Tree, base: &Tree, conflicts: &[String]) -> Vec<FileEntry> {
    let mut files: Vec<FileEntry> = tree
        .iter()
        .map(|(path, entry)| FileEntry {
            path: path.to_owned(),
            size: entry.size,
            sha256: entry.sha256.clone(),
            kind: kind_of(path),
            status: if conflicts.iter().any(|c| c == path) {
                "conflict"
            } else {
                match base.get(path) {
                    None => "added",
                    Some(b) if b.sha256 == entry.sha256 => "unchanged",
                    Some(_) => "modified",
                }
            },
        })
        .collect();
    files.extend(
        base.iter()
            .filter(|(path, _)| tree.get(path).is_none())
            .map(|(path, entry)| FileEntry {
                path: path.to_owned(),
                size: entry.size,
                sha256: entry.sha256.clone(),
                kind: kind_of(path),
                status: if conflicts.iter().any(|c| c == path) {
                    "conflict"
                } else {
                    "deleted"
                },
            }),
    );
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// What a theme file is: its manifest, a template, or an asset (under `assets/`).
fn kind_of(path: &str) -> &'static str {
    if path == "theme.toml" {
        "manifest"
    } else if path.starts_with("assets/") {
        "asset"
    } else {
        "template"
    }
}

/// One file of theme `theme_id` as of `from` (default `live`; `read_theme_file`): a text
/// file as is (`utf8`), an image or a font, or any bytes that are not UTF-8, as `base64`.
/// The built-in's files read as a fork of it would copy them ([`builtin_tree`]).
pub async fn read_file(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    path: &str,
    from: Option<&str>,
) -> Result<FileContent, AdminError> {
    editor(who)?;
    let from = match from {
        Some(raw) => StateRef::parse(raw, "from")?,
        None => StateRef::Live,
    };
    let stored = stored(state);
    if let Some(files) = builtin_tree(&stored, theme_id, from).await? {
        return Ok(content_of(builtin_file(&files, path)?));
    }
    let side = side_alone(&stored, theme_id, from).await?;
    let file = stored.read_file_on(theme_id, side, path).await.refused()?;
    Ok(content_of(file))
}

/// A stored file as the wire carries it: UTF-8 text as is; an image, a font or
/// bytes that are not UTF-8 as base64 ([`encode_content`]).
pub(super) fn content_of(file: FileAt) -> FileContent {
    let binary = is_binary_asset(&file.path);
    let (encoding, content) = encode_content(file.bytes, binary);
    FileContent {
        path: file.path,
        sha256: file.sha256,
        size: file.size,
        encoding,
        content,
    }
}

#[cfg(test)]
mod tests {
    use ferropress_serve::themes::stored::TreeEntry;

    use super::*;

    fn tree(files: &[(&str, &str)]) -> Tree {
        let mut tree = Tree::new();
        for (path, content) in files {
            tree.insert((*path).to_owned(), TreeEntry::of(content.as_bytes()));
        }
        tree
    }

    #[test]
    fn each_file_is_marked_against_the_base() {
        let base = tree(&[
            ("theme.toml", "id"),
            ("base.html", "a"),
            ("assets/site.css", "x"),
            ("home.html", "h"),
        ]);
        let draft = tree(&[
            ("theme.toml", "id"),
            ("base.html", "b"),
            ("assets/new.css", "n"),
            ("home.html", "h2"),
        ]);
        let listed: Vec<(String, &str, &str)> = entries(&draft, &base, &["home.html".to_owned()])
            .into_iter()
            .map(|e| (e.path, e.kind, e.status))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("assets/new.css".to_owned(), "asset", "added"),
                ("assets/site.css".to_owned(), "asset", "deleted"),
                ("base.html".to_owned(), "template", "modified"),
                ("home.html".to_owned(), "template", "conflict"),
                ("theme.toml".to_owned(), "manifest", "unchanged"),
            ]
        );
    }

    #[test]
    fn an_image_or_a_font_is_base64_by_its_path_and_text_is_utf8() {
        let at = |path: &str, bytes: &[u8]| {
            let file = content_of(FileAt {
                path: path.to_owned(),
                sha256: String::new(),
                size: bytes.len() as u64,
                bytes: bytes.to_vec(),
            });
            (file.encoding, file.content)
        };
        assert_eq!(at("assets/css/a.css", b"a{}"), ("utf8", "a{}".to_owned()));
        assert_eq!(
            at("assets/img/dot.gif", b"GIF89a"),
            ("base64", "R0lGODlh".to_owned()),
            "an image is base64 even when its bytes happen to be UTF-8"
        );
        assert_eq!(at("assets/fonts/a.WOFF2", b"wOF2").0, "base64");
        assert_eq!(at("assets/x.txt", &[0xff]), ("base64", "/w==".to_owned()));
    }
}
