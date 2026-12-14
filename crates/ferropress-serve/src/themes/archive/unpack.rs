//! Reading an uploaded zip into a theme tree, refusing hostile archives (module docs of
//! [`super`]).

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use zip::ZipArchive;

use crate::themes::assets::{ASSETS_DIR, MAX_ASSET_BYTES, MAX_ASSET_FILES, MAX_THEME_ASSET_BYTES};
use crate::themes::files::{MANIFEST, ThemeFiles, is_text_file};
use crate::themes::gate::{Issue, MAX_TEXT_FILE_BYTES};

use super::limits::{
    END_RECORD_BYTES, ENTRY_RECORD_BYTES, IGNORED_BYTES, MACOS_FORKS, MAX_ARCHIVE_ENTRIES,
    MAX_ARCHIVE_NAME_BYTES, compressed_allowance,
};

/// A theme tree read from an archive.
#[derive(Debug, Clone)]
pub struct Unpacked {
    /// The theme tree: `theme.toml`, the templates and the assets.
    pub files: ThemeFiles,
    /// The folder at the archive's top that held the tree, when it was nested in one.
    pub folder: Option<String>,
    /// The archive's files that are not part of a theme tree, by their path in the archive,
    /// ignored as the folder loader ignores them.
    pub ignored: Vec<String>,
}

/// Why an archive was refused: a message, and the findings, each naming its path in the
/// archive where it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveRefusal {
    pub message: String,
    pub problems: Vec<Issue>,
}

impl ArchiveRefusal {
    fn one(check: &str, path: Option<&str>, message: String) -> Self {
        let issue = Issue::error(check, message.clone());
        Self {
            message,
            problems: vec![match path {
                Some(path) => issue.in_file(path, None),
                None => issue,
            }],
        }
    }

    fn many(message: String, problems: Vec<Issue>) -> Self {
        Self { message, problems }
    }
}

/// One file entry of the archive, before its bytes are read.
struct Entry {
    index: usize,
    name: String,
    size: u64,
    /// What it takes in the archive, as stored or compressed.
    compressed: u64,
}

/// An archive's file entries, and what its folder entries take in it.
struct Listing {
    files: Vec<Entry>,
    folder_bytes: u64,
}

/// Read `archive`, a zip of a theme folder, into its theme tree (module docs of [`super`]).
pub fn unpack_theme(archive: &[u8]) -> Result<Unpacked, ArchiveRefusal> {
    let mut zip = ZipArchive::new(Cursor::new(archive)).map_err(|e| {
        ArchiveRefusal::one(
            "zip-format",
            None,
            format!("the upload is not a zip archive that can be read: {e}"),
        )
    })?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(ArchiveRefusal::one(
            "zip-entries",
            None,
            format!(
                "the archive lists {} entries; a theme archive may list at most \
                 {MAX_ARCHIVE_ENTRIES}",
                zip.len()
            ),
        ));
    }
    if zip.has_duplicate_names() {
        return Err(ArchiveRefusal::one(
            "zip-duplicate",
            None,
            "the archive lists the same path more than once, so which file it means is \
             ambiguous"
                .to_owned(),
        ));
    }

    let Listing {
        files: entries,
        folder_bytes,
    } = list_files(&mut zip)?;
    check_records(archive.len(), zip.len(), &entries, folder_bytes)?;
    let folder = tree_folder(&entries)?;
    let prefix = folder.as_ref().map(|f| format!("{f}/")).unwrap_or_default();

    let mut tree = Vec::new();
    let mut beside = Vec::new();
    for entry in entries {
        match entry.name.strip_prefix(&prefix).and_then(tree_path) {
            Some(path) => tree.push((path, entry)),
            None => beside.push(entry),
        }
    }
    check_ignored(&beside, folder_bytes)?;
    let ignored = beside.into_iter().map(|e| e.name).collect();
    check_collisions(&tree)?;
    let assets = tree.iter().filter(|(p, _)| is_asset(p)).count();
    if assets > MAX_ASSET_FILES {
        return Err(ArchiveRefusal::one(
            "asset-count",
            None,
            format!("the theme holds {assets} assets; a theme may hold at most {MAX_ASSET_FILES}"),
        ));
    }

    let mut files = BTreeMap::new();
    let mut asset_total: u64 = 0;
    for (path, entry) in tree {
        let bytes = read_capped(&mut zip, &entry, &path, &mut asset_total)?;
        files.insert(path, bytes);
    }
    let files = ThemeFiles::new(files).map_err(|message| {
        // Every path was admitted by `tree_path`, which keeps only tree paths; this is the
        // tree's own check, kept as the last word on what a tree may hold.
        ArchiveRefusal::one("zip-path", None, message)
    })?;
    Ok(Unpacked {
        files,
        folder,
        ignored,
    })
}

/// Every file entry, in archive order, after refusing unsafe paths, symlinks and encrypted
/// entries. Folder entries are dropped, but for what they take: a tree is its files.
fn list_files(zip: &mut ZipArchive<Cursor<&[u8]>>) -> Result<Listing, ArchiveRefusal> {
    let mut entries = Vec::new();
    let mut folder_bytes: u64 = 0;
    for index in 0..zip.len() {
        let file = zip.by_index_raw(index).map_err(|e| {
            ArchiveRefusal::one(
                "zip-format",
                None,
                format!("reading entry {index} of the archive: {e}"),
            )
        })?;
        let name = file.name().map_err(|e| {
            ArchiveRefusal::one(
                "zip-path",
                None,
                format!("entry {index} of the archive has a name that cannot be read: {e}"),
            )
        })?;
        let name = name.into_owned();
        if name.len() > MAX_ARCHIVE_NAME_BYTES {
            return Err(ArchiveRefusal::one(
                "zip-path",
                None,
                format!(
                    "entry {index} of the archive has a path {} bytes long; packing a theme \
                     makes none longer than {MAX_ARCHIVE_NAME_BYTES}",
                    name.len()
                ),
            ));
        }
        unsafe_path(&name).map_or(Ok(()), |why| {
            Err(ArchiveRefusal::one(
                "zip-path",
                Some(&name),
                format!(
                    "the archive path {name:?} {why}, so it could be written outside the theme"
                ),
            ))
        })?;
        if file.is_symlink() {
            return Err(ArchiveRefusal::one(
                "zip-symlink",
                Some(&name),
                format!(
                    "{name:?} is a symbolic link; a theme archive holds only files and folders"
                ),
            ));
        }
        if file.encrypted() {
            return Err(ArchiveRefusal::one(
                "zip-encrypted",
                Some(&name),
                format!("{name:?} is encrypted; upload an archive without a password"),
            ));
        }
        if file.is_dir() {
            folder_bytes = folder_bytes.saturating_add(file.compressed_size());
            continue;
        }
        entries.push(Entry {
            index,
            size: file.size(),
            compressed: file.compressed_size(),
            name,
        });
    }
    Ok(Listing {
        files: entries,
        folder_bytes,
    })
}

/// Refuse an archive whose own records (everything but its entries' stored or compressed
/// bytes) take more than [`ENTRY_RECORD_BYTES`] for each of its `listed` entries and
/// [`END_RECORD_BYTES`] for the archive (`super::limits`).
fn check_records(
    len: usize,
    listed: usize,
    files: &[Entry],
    folder_bytes: u64,
) -> Result<(), ArchiveRefusal> {
    let data = files
        .iter()
        .fold(folder_bytes, |sum, e| sum.saturating_add(e.compressed));
    let records = (len as u64).saturating_sub(data);
    let allowed = (listed * ENTRY_RECORD_BYTES + END_RECORD_BYTES) as u64;
    if records > allowed {
        return Err(ArchiveRefusal::one(
            "zip-records",
            None,
            format!(
                "the archive's headers and other bytes outside its files come to {records} \
                 bytes; for {listed} entries a zip tool writes at most {allowed}"
            ),
        ));
    }
    Ok(())
}

/// Refuse files beside the theme (`beside`, and folder entries taking `folder_bytes`) that
/// take more than [`IGNORED_BYTES`] in the archive in all (`super::limits`), naming the
/// largest.
fn check_ignored(beside: &[Entry], folder_bytes: u64) -> Result<(), ArchiveRefusal> {
    let total = beside
        .iter()
        .fold(folder_bytes, |sum, e| sum.saturating_add(e.compressed));
    if total <= IGNORED_BYTES as u64 {
        return Ok(());
    }
    let mut largest: Vec<&Entry> = beside.iter().collect();
    largest.sort_by(|a, b| b.compressed.cmp(&a.compressed).then(a.name.cmp(&b.name)));
    let problems = largest
        .iter()
        .take(5)
        .map(|e| {
            Issue::error(
                "zip-extras",
                format!(
                    "{} is not part of the theme and takes {} bytes in the archive",
                    e.name, e.compressed
                ),
            )
            .in_file(e.name.clone(), None)
        })
        .collect();
    Err(ArchiveRefusal::many(
        format!(
            "the files beside the theme take {total} bytes in the archive, more than the \
             {IGNORED_BYTES} an import ignores; zip the theme folder without them"
        ),
        problems,
    ))
}

/// Why archive path `name` is unsafe, or `None` when it stays inside the folder it is
/// unpacked into. Stricter than resolving it: a `..` anywhere is refused, even one that
/// would resolve inside, since no theme needs one.
fn unsafe_path(name: &str) -> Option<&'static str> {
    if name.contains('\0') {
        Some("holds a NUL byte")
    } else if name.contains('\\') {
        Some("uses a backslash (archive paths are separated by '/')")
    } else if name.starts_with('/') {
        Some("is absolute")
    } else if name
        .split('/')
        .next()
        .is_some_and(|c| c.len() >= 2 && c.ends_with(':'))
    {
        Some("starts with a drive letter")
    } else if name.split('/').any(|c| c == "..") {
        Some("climbs out of its folder with '..'")
    } else if name.is_empty() {
        Some("is empty")
    } else {
        None
    }
}

/// Whether `name` is something a file manager adds beside what was packed: macOS's
/// resource forks, or a hidden file at the top.
fn incidental(name: &str) -> bool {
    let top = name.split('/').next().unwrap_or(name);
    top == MACOS_FORKS || top.starts_with('.')
}

/// The folder at the archive's top that holds the theme, if it is nested in one: `None`
/// when `theme.toml` is at the top, `Some(folder)` when every file (but the incidental
/// ones) sits in that one folder and `folder/theme.toml` exists. Refused otherwise.
fn tree_folder(entries: &[Entry]) -> Result<Option<String>, ArchiveRefusal> {
    if entries.iter().any(|e| e.name == MANIFEST) {
        return Ok(None);
    }
    let mut tops = entries
        .iter()
        .filter(|e| !incidental(&e.name))
        .filter_map(|e| e.name.split_once('/').map(|(top, _)| top));
    let nested = match tops.next() {
        Some(first)
            if tops.all(|t| t == first)
                && entries
                    .iter()
                    .filter(|e| !incidental(&e.name))
                    .all(|e| e.name.contains('/'))
                && entries
                    .iter()
                    .any(|e| e.name == format!("{first}/{MANIFEST}")) =>
        {
            Some(first.to_owned())
        }
        _ => None,
    };
    nested.map(Some).ok_or_else(|| layout_refusal(entries))
}

/// Why an archive with no theme at its top, or one folder down, is refused, naming where
/// its `theme.toml` is when it has one: the most useful thing to say about how it was zipped.
fn layout_refusal(entries: &[Entry]) -> ArchiveRefusal {
    let manifest = entries
        .iter()
        .map(|e| e.name.as_str())
        .find(|n| n.rsplit('/').next() == Some(MANIFEST));
    let hidden = manifest
        .and_then(|n| n.split_once('/'))
        .filter(|(top, rest)| top.starts_with('.') && *rest == MANIFEST);
    let message = match (manifest, hidden) {
        (_, Some((top, _))) => format!(
            "the theme is inside the hidden folder {top:?}, and a hidden file or folder at \
             the archive's top is ignored (as a file manager adds them beside what was \
             packed); rename the folder so its name does not start with '.' and zip it again"
        ),
        (Some(found), None) => format!(
            "the archive's {MANIFEST} is at {found:?}, but it must be at the archive's top or \
             inside one folder at its top, with every other file beside it; zip the theme \
             folder itself (the one that holds {MANIFEST})"
        ),
        (None, None) => format!(
            "the archive has no {MANIFEST} at its top or inside one folder at its top; zip \
             the theme folder itself (the one that holds {MANIFEST})"
        ),
    };
    ArchiveRefusal::one("zip-layout", None, message)
}

/// `rel`, a path inside the theme folder, when it is part of a theme tree (`theme.toml`, a
/// template, a page template file, or a visible file under `assets/`); `None` for anything the
/// loader ignores.
fn tree_path(rel: &str) -> Option<String> {
    if is_text_file(rel) {
        return Some(rel.to_owned());
    }
    let asset = rel.strip_prefix(ASSETS_DIR)?.strip_prefix('/')?;
    // A hidden file or folder under `assets/` (`.DS_Store`, `._logo.png`) is skipped, as the
    // folder loader skips it. An empty component (`assets//x`) is no file a folder can hold,
    // so it stays in and the tree's own path check refuses it.
    let hidden = asset.split('/').any(|c| c.starts_with('.'));
    (!hidden).then(|| rel.to_owned())
}

fn is_asset(path: &str) -> bool {
    path.strip_prefix(ASSETS_DIR)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Refuse two tree files whose paths differ only in case, and a file standing where
/// another file's folder goes (compared case-insensitively too): either would collide on a
/// case-insensitive disk, or when the theme is exported into a folder.
fn check_collisions(tree: &[(String, Entry)]) -> Result<(), ArchiveRefusal> {
    let mut files: HashMap<String, &str> = HashMap::new();
    let mut problems = Vec::new();
    for (path, _) in tree {
        if let Some(other) = files.insert(path.to_lowercase(), path) {
            problems.push(
                Issue::error(
                    "zip-case",
                    format!(
                        "{path:?} and {other:?} differ only in case, so they would be one file \
                         on a case-insensitive disk"
                    ),
                )
                .in_file(path.clone(), None),
            );
        }
    }
    for (path, _) in tree {
        let mut folder = String::new();
        for component in path.split('/').take(path.split('/').count() - 1) {
            if !folder.is_empty() {
                folder.push('/');
            }
            folder.push_str(component);
            if let Some(file) = files.get(&folder.to_lowercase()) {
                problems.push(
                    Issue::error(
                        "zip-collision",
                        format!("{path:?} needs a folder where the file {file:?} is"),
                    )
                    .in_file(path.clone(), None),
                );
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(ArchiveRefusal::many(
            "the archive holds paths that collide".to_owned(),
            problems,
        ))
    }
}

/// The bytes of `entry` (tree path `path`), inflated through a cap of its own limit, with
/// `asset_total` counting every asset byte inflated so far against the theme's total. The
/// header's claimed size is only used to refuse early; the cap holds whatever it claims.
fn read_capped(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    entry: &Entry,
    path: &str,
    asset_total: &mut u64,
) -> Result<Vec<u8>, ArchiveRefusal> {
    let asset = is_asset(path);
    let cap = if asset {
        MAX_ASSET_BYTES
    } else {
        MAX_TEXT_FILE_BYTES as u64
    };
    let too_large = |size: String| {
        let (check, what) = if asset {
            ("asset-size", "an asset")
        } else {
            ("text-size", "theme.toml or a template")
        };
        ArchiveRefusal::one(
            check,
            Some(path),
            format!("{path} is {size} bytes; {what} may be at most {cap} bytes"),
        )
    };
    if entry.size > cap {
        return Err(too_large(entry.size.to_string()));
    }
    let room = MAX_THEME_ASSET_BYTES - *asset_total;
    let total_exceeded = || {
        ArchiveRefusal::one(
            "asset-total",
            Some(path),
            format!(
                "the theme's assets come to more than {MAX_THEME_ASSET_BYTES} bytes, the most a \
                 theme may hold"
            ),
        )
    };
    if asset && entry.size > room {
        return Err(total_exceeded());
    }
    let allowed = compressed_allowance(entry.size);
    if entry.compressed > allowed {
        return Err(ArchiveRefusal::one(
            "zip-compression",
            Some(path),
            format!(
                "{path} takes {} bytes in the archive for {} bytes of file, where a zip tool \
                 takes at most {allowed}; zip the theme again",
                entry.compressed, entry.size
            ),
        ));
    }
    let limit = if asset { cap.min(room) } else { cap };
    let file = zip
        .by_index(entry.index)
        .map_err(|e| unreadable(path, &e.to_string()))?;
    let mut bytes = Vec::with_capacity(entry.size.min(limit) as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| unreadable(path, &e.to_string()))?;
    let read = bytes.len() as u64;
    if read > limit {
        // More bytes than the header claimed: the cap stopped the inflation here.
        return Err(if read > cap {
            too_large(format!("more than {cap}"))
        } else {
            total_exceeded()
        });
    }
    if read != entry.size {
        return Err(unreadable(
            path,
            &format!("it holds {read} bytes but its header says {}", entry.size),
        ));
    }
    if asset {
        *asset_total += read;
    }
    Ok(bytes)
}

fn unreadable(path: &str, why: &str) -> ArchiveRefusal {
    ArchiveRefusal::one(
        "zip-read",
        Some(path),
        format!("{path} cannot be read from the archive: {why}"),
    )
}
