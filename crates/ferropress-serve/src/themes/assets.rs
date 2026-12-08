//! A theme's static assets: the files under `<theme>/assets/` (CSS, JS, images, fonts),
//! served at `/_fp/theme/<theme-id>/<version>/<path>`.
//!
//! Assets are read into memory when the theme loads, alongside its templates, so a theme is
//! one self-contained value no matter where it came from: a folder on disk or an in-memory
//! [`ThemeFiles`](super::files::ThemeFiles) tree such as a stored revision. Serving never touches the filesystem, so a request path can only ever name a
//! file that was admitted here; there is nothing to traverse.
//!
//! **One version per theme.** `<version>` is a hash over every asset's path and bytes, so
//! any asset change gives every asset a new URL. A per-file hash would bust less, but it
//! would break relative references between assets (`url(../img/bg.png)` in a stylesheet
//! must land in the same version folder), which theme CSS relies on everywhere.
//!
//! **What is admitted from a folder.** Regular files under `assets/`, recursively, whose
//! every path component is a visible name (no leading `.`) of valid UTF-8. A symlink is
//! followed only when its target resolves inside the theme's own `assets/` folder, to a path
//! that is itself visible; one that points anywhere else (outside the theme, or at the theme's
//! templates, manifest or a hidden file) is refused and logged. So nothing but `assets/` is
//! ever served. Size caps ([`MAX_ASSET_BYTES`], [`MAX_THEME_ASSET_BYTES`], [`MAX_ASSET_FILES`])
//! reject the whole theme, like any other load error, so a mistake can't balloon memory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use sha2::{Digest, Sha256};

use super::files::MAX_PATH_BYTES;

/// The URL prefix every theme asset is served under: `/_fp/theme/<id>/<version>/<path>`.
pub const THEME_ASSET_URL_PREFIX: &str = "/_fp/theme/";

/// The folder inside a theme that holds its assets.
pub const ASSETS_DIR: &str = "assets";

/// The largest single asset a theme may ship (16 MiB).
pub const MAX_ASSET_BYTES: u64 = 16 * 1024 * 1024;
/// The most asset bytes one theme may ship in total (64 MiB).
pub const MAX_THEME_ASSET_BYTES: u64 = 64 * 1024 * 1024;
/// The most asset files one theme may ship.
pub const MAX_ASSET_FILES: usize = 4096;

/// Characters escaped in one URL path segment: controls, space, the URL delimiters, and every
/// HTML-special character, so the URL can be emitted into markup unescaped (`asset_url` marks
/// it safe).
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'&')
    .add(b'\'')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}');

/// One asset, ready to serve: its bytes, `Content-Type` and strong `ETag`.
#[derive(Clone, Debug)]
pub struct ThemeAsset {
    /// The file's bytes (cheap to clone: reference-counted).
    pub bytes: Bytes,
    /// The `Content-Type` guessed from the file extension (`charset=utf-8` on text types).
    pub content_type: String,
    /// A strong `ETag` over the bytes, quoted, e.g. `"3f2a…"`.
    pub etag: String,
}

/// Every asset one theme ships, keyed by its path relative to `assets/` (`css/site.css`),
/// plus the theme-wide version that goes in each URL.
#[derive(Clone, Debug)]
pub struct ThemeAssets {
    version: String,
    files: BTreeMap<String, ThemeAsset>,
}

impl ThemeAssets {
    /// A theme with no assets (the built-in theme inlines its CSS and script).
    pub fn empty() -> Self {
        Self::from_files(BTreeMap::new()).expect("an empty asset set is valid")
    }

    /// Build the asset set from `(relative path, bytes)` pairs: the source-agnostic
    /// constructor a disk folder or a store row both feed. Every path must be a valid asset
    /// path ([`valid_asset_path`]) no longer than [`MAX_PATH_BYTES`] under `assets/`, and the
    /// caps must hold, or the whole set is refused.
    pub fn from_files(files: BTreeMap<String, Vec<u8>>) -> Result<Self, String> {
        if files.len() > MAX_ASSET_FILES {
            return Err(format!(
                "the theme ships {} assets; at most {MAX_ASSET_FILES} are allowed",
                files.len()
            ));
        }
        let mut total: u64 = 0;
        let mut version = Sha256::new();
        let mut admitted = BTreeMap::new();
        for (path, bytes) in files {
            if !valid_asset_path(&path) {
                return Err(format!("invalid asset path {path:?}"));
            }
            let tree_len = ASSETS_DIR.len() + 1 + path.len();
            if tree_len > MAX_PATH_BYTES {
                return Err(format!(
                    "asset path {path:?} is {tree_len} bytes long with its {ASSETS_DIR}/ \
                     folder; a theme path may be at most {MAX_PATH_BYTES}"
                ));
            }
            let len = bytes.len() as u64;
            if len > MAX_ASSET_BYTES {
                return Err(format!(
                    "asset {path:?} is {len} bytes; the limit is {MAX_ASSET_BYTES}"
                ));
            }
            total += len;
            if total > MAX_THEME_ASSET_BYTES {
                return Err(format!(
                    "the theme's assets exceed {MAX_THEME_ASSET_BYTES} bytes in total"
                ));
            }
            let digest = Sha256::digest(&bytes);
            // Path and content both feed the version: a rename is a change too. The length
            // prefix keeps `a` + `bc` distinct from `ab` + `c`.
            version.update((path.len() as u64).to_le_bytes());
            version.update(path.as_bytes());
            version.update(digest);
            let asset = ThemeAsset {
                content_type: content_type_for(&path),
                etag: format!("\"{}\"", hex(&digest[..16])),
                bytes: Bytes::from(bytes),
            };
            admitted.insert(path, asset);
        }
        Ok(Self {
            version: hex(&version.finalize()[..8]),
            files: admitted,
        })
    }

    /// The theme-wide version that goes in every asset URL.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The asset at `path` (relative to `assets/`), if the theme ships it.
    pub fn get(&self, path: &str) -> Option<&ThemeAsset> {
        self.files.get(path)
    }

    /// Every shipped path, in order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The `asset_url` map a theme engine is given: every shipped path → its public URL for
    /// theme `theme_id`.
    pub fn url_map(&self, theme_id: &str) -> BTreeMap<String, String> {
        self.paths()
            .map(|p| (p.to_owned(), asset_url(theme_id, &self.version, p)))
            .collect()
    }

    /// [`url_map`](Self::url_map) with every URL under the prefix `base` instead of the
    /// theme's public one ([`asset_url_under`]).
    pub fn url_map_under(&self, base: &str) -> BTreeMap<String, String> {
        self.paths()
            .map(|p| (p.to_owned(), asset_url_under(base, &self.version, p)))
            .collect()
    }
}

/// Read the admitted files under `<theme_dir>/assets/` as `(path relative to assets/, bytes)`
/// (absent → none). See the module docs for what is admitted; a refused hidden file or
/// escaping symlink is logged and skipped, while an I/O error or a broken cap fails the read.
/// The caps are checked before each file is read, so an oversized file is never loaded.
pub(super) fn read_assets_dir(theme_dir: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let root = theme_dir.join(ASSETS_DIR);
    match std::fs::symlink_metadata(&root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("reading {}: {e}", root.display())),
        Ok(_) => {}
    }
    let resolve = |path: &Path| {
        path.canonicalize()
            .map_err(|e| format!("resolving {}: {e}", path.display()))
    };
    // `assets/` must be the theme's own folder, not a symlink: one pointing at the theme
    // itself (`assets -> .`) or another of its folders would serve its templates, manifest
    // or `.git` as assets.
    let assets_root = resolve(&root)?;
    if assets_root != resolve(theme_dir)?.join(ASSETS_DIR) {
        tracing::warn!(
            path = %root.display(),
            target = %assets_root.display(),
            "refusing a theme assets folder that is a symlink; assets/ must be a real folder"
        );
        return Ok(BTreeMap::new());
    }
    let mut walk = Walk {
        assets_root,
        files: BTreeMap::new(),
        total: 0,
        ancestors: Vec::new(),
    };
    walk.dir(&root, "")?;
    Ok(walk.files)
}

/// The public URL of asset `path` of theme `theme_id` at `version`. Each path segment is
/// percent-encoded, so an asset named `my font.woff2` still yields a valid URL, and the result
/// holds no HTML-special character (theme ids are `[A-Za-z0-9_-]`, versions hex).
pub fn asset_url(theme_id: &str, version: &str, path: &str) -> String {
    asset_url_under(
        &format!("{THEME_ASSET_URL_PREFIX}{theme_id}"),
        version,
        path,
    )
}

/// The URL of asset `path` at `version` under the URL prefix `base` (no trailing `/`):
/// `{base}/{version}/{path}`, each path segment percent-encoded as in [`asset_url`]. The
/// theme preview serves a draft's assets under its own, token-bearing prefix.
pub fn asset_url_under(base: &str, version: &str, path: &str) -> String {
    let mut url = format!("{base}/{version}");
    for segment in path.split('/') {
        url.push('/');
        url.extend(utf8_percent_encode(segment, SEGMENT));
    }
    url
}

/// Whether `path` is an admissible asset path: `/`-separated, relative, every component a
/// non-empty visible name (not starting with `.`, so no `.`/`..`/dotfiles), with no
/// backslash or control character.
pub fn valid_asset_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|c| {
            !c.is_empty()
                && !c.starts_with('.')
                && !c.contains('\\')
                && !c.chars().any(char::is_control)
        })
}

/// The `Content-Type` for an asset path, from its extension; text types say `utf-8`.
fn content_type_for(path: &str) -> String {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let textual = mime.type_() == mime_guess::mime::TEXT
        || matches!(
            mime.essence_str(),
            "application/javascript" | "application/json" | "image/svg+xml"
        );
    if textual && mime.get_param(mime_guess::mime::CHARSET).is_none() {
        format!("{}; charset=utf-8", mime.essence_str())
    } else {
        mime.to_string()
    }
}

/// Lowercase hex of `bytes`.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The recursive `assets/` walk: what has been admitted so far, and the directories being
/// walked right now (so a directory symlink back up the tree can't loop).
struct Walk {
    /// The canonical `assets/` folder: every admitted file resolves inside it.
    assets_root: PathBuf,
    files: BTreeMap<String, Vec<u8>>,
    total: u64,
    ancestors: Vec<PathBuf>,
}

impl Walk {
    /// Admit every visible file under `dir`, whose path relative to `assets/` is `prefix`.
    fn dir(&mut self, dir: &Path, prefix: &str) -> Result<(), String> {
        let canonical = self.admitted_target(dir)?;
        let Some(canonical) = canonical else {
            return Ok(());
        };
        if self.ancestors.contains(&canonical) {
            tracing::warn!(path = %dir.display(), "skipping a theme asset symlink that loops");
            return Ok(());
        }
        self.ancestors.push(canonical);
        let walked = self.entries(dir, prefix);
        self.ancestors.pop();
        walked
    }

    /// Admit the entries of `dir` (already checked to be inside the theme and not a loop).
    fn entries(&mut self, dir: &Path, prefix: &str) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("reading {}: {e}", dir.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("reading {}: {e}", dir.display()))?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                tracing::warn!(path = %path.display(), "skipping a theme asset whose name is not UTF-8");
                continue;
            };
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if !valid_asset_path(&rel) {
                // Hidden files (`.DS_Store`, editor swap files, `.git`) are never served.
                tracing::debug!(path = %path.display(), "skipping a hidden theme asset");
                continue;
            }
            // `metadata` follows a symlink; `admitted_target` below checks where it lands.
            let meta = match std::fs::metadata(&path) {
                Ok(meta) => meta,
                Err(e) if entry.file_type().is_ok_and(|t| t.is_symlink()) => {
                    tracing::warn!(path = %path.display(), error = %e, "skipping a dangling theme asset symlink");
                    continue;
                }
                Err(e) => return Err(format!("reading {}: {e}", path.display())),
            };
            if meta.is_dir() {
                self.dir(&path, &rel)?;
            } else if meta.is_file() {
                if self.admitted_target(&path)?.is_none() {
                    continue;
                }
                self.file(&path, rel, meta.len())?;
            }
        }
        Ok(())
    }

    /// Read one admitted file, enforcing the caps before reading so an oversized file is
    /// never loaded.
    fn file(&mut self, path: &Path, rel: String, len: u64) -> Result<(), String> {
        if len > MAX_ASSET_BYTES {
            return Err(format!(
                "asset {rel:?} is {len} bytes; the limit is {MAX_ASSET_BYTES}"
            ));
        }
        self.total += len;
        if self.total > MAX_THEME_ASSET_BYTES {
            return Err(format!(
                "the theme's assets exceed {MAX_THEME_ASSET_BYTES} bytes in total"
            ));
        }
        if self.files.len() >= MAX_ASSET_FILES {
            return Err(format!(
                "the theme ships more than {MAX_ASSET_FILES} assets"
            ));
        }
        let bytes = std::fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
        self.files.insert(rel, bytes);
        Ok(())
    }

    /// `path`'s canonical form when it resolves to a visible path inside `assets/`; `None`
    /// (logged) when a symlink takes it anywhere else.
    fn admitted_target(&self, path: &Path) -> Result<Option<PathBuf>, String> {
        let canonical = path
            .canonicalize()
            .map_err(|e| format!("resolving {}: {e}", path.display()))?;
        let visible = canonical.strip_prefix(&self.assets_root).is_ok_and(|rel| {
            rel.components()
                .all(|c| !c.as_os_str().to_string_lossy().starts_with('.'))
        });
        if visible {
            Ok(Some(canonical))
        } else {
            tracing::warn!(
                path = %path.display(),
                target = %canonical.display(),
                "refusing a theme asset symlink that points outside assets/ or at a hidden file"
            );
            Ok(None)
        }
    }
}
