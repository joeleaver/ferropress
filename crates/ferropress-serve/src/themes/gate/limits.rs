//! Step 1: the limits of `docs/design/theme-editing.md` section 4.5 that hold file by file and
//! across the tree. [`check_file`] and [`check_asset_totals`] are public so a draft write can
//! refuse a bad file or an oversized tree at once, before any gate run; [`check_tree`] is the
//! gate's step. These are the only copy of the section 4.5 limits.

use super::report::Issue;
use crate::themes::assets::{ASSETS_DIR, MAX_ASSET_BYTES, MAX_ASSET_FILES, MAX_THEME_ASSET_BYTES};
use crate::themes::files::{ThemeFiles, check_tree_path};

/// The largest `theme.toml` or template, in bytes.
pub const MAX_TEXT_FILE_BYTES: usize = 1024 * 1024;

/// The asset file types a stored theme may hold (lowercase extensions). An `.html` or `.xml`
/// asset would be a page on the site's own origin, so stored themes refuse them (Q6).
pub const STORED_ASSET_TYPES: [&str; 18] = [
    "css", "js", "mjs", "map", "json", "txt", "svg", "png", "jpg", "jpeg", "gif", "webp", "avif",
    "ico", "woff", "woff2", "ttf", "otf",
];

/// The text asset types among [`STORED_ASSET_TYPES`]: UTF-8 text that the code editor opens.
pub const TEXT_ASSET_TYPES: [&str; 7] = ["css", "js", "mjs", "map", "json", "txt", "svg"];

/// The binary asset types among [`STORED_ASSET_TYPES`]: images and fonts. Their bytes are
/// never read as text: they travel as base64, show as sizes in a diff, and go into an
/// export patch as a git binary patch.
pub const BINARY_ASSET_TYPES: [&str; 11] = [
    "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "woff", "woff2", "ttf", "otf",
];

/// The lowercase extension of asset `path` (under `assets/`), `""` when it has none; `None`
/// for the manifest and the templates.
pub fn asset_extension(path: &str) -> Option<String> {
    let rel = path.strip_prefix(ASSETS_DIR)?.strip_prefix('/')?;
    let name = rel.rsplit('/').next().unwrap_or(rel);
    Some(
        name.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default(),
    )
}

/// Whether `path` is an asset of a [`BINARY_ASSET_TYPES`] type (an image or a font).
pub fn is_binary_asset(path: &str) -> bool {
    asset_extension(path).is_some_and(|ext| BINARY_ASSET_TYPES.contains(&ext.as_str()))
}

/// The per-file limits for one file of a stored theme: a path the loader reads, `theme.toml`
/// and templates UTF-8 and at most [`MAX_TEXT_FILE_BYTES`], an asset at most
/// [`MAX_ASSET_BYTES`] and of a [`STORED_ASSET_TYPES`] type. Empty when the file is fine.
pub fn check_file(path: &str, bytes: &[u8]) -> Vec<Issue> {
    if let Err(message) = check_tree_path(path) {
        return vec![Issue::error("path", message).in_file(path, None)];
    }
    let mut issues = Vec::new();
    match path
        .strip_prefix(ASSETS_DIR)
        .and_then(|p| p.strip_prefix('/'))
    {
        Some(rel) => {
            if bytes.len() as u64 > MAX_ASSET_BYTES {
                issues.push(
                    Issue::error(
                        "asset-size",
                        format!(
                            "{path} is {} bytes; an asset may be at most {MAX_ASSET_BYTES} bytes",
                            bytes.len()
                        ),
                    )
                    .in_file(path, None),
                );
            }
            if let Some(issue) = asset_type_issue(rel) {
                issues.push(issue.in_file(path, None));
            }
        }
        None => {
            if bytes.len() > MAX_TEXT_FILE_BYTES {
                issues.push(
                    Issue::error(
                        "text-size",
                        format!(
                            "{path} is {} bytes; theme.toml and each template may be at most \
                             {MAX_TEXT_FILE_BYTES} bytes",
                            bytes.len()
                        ),
                    )
                    .in_file(path, None),
                );
            }
            if let Err(e) = std::str::from_utf8(bytes) {
                let line = super::line_at_bytes(bytes, e.valid_up_to());
                issues.push(
                    Issue::error(
                        "text-encoding",
                        format!("{path} is not valid UTF-8 (byte {})", e.valid_up_to()),
                    )
                    .in_file(path, Some(line)),
                );
            }
        }
    }
    issues
}

/// Why asset `rel` (relative to `assets/`) has a type a stored theme may not hold, if it does.
fn asset_type_issue(rel: &str) -> Option<Issue> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .filter(|ext| !ext.is_empty());
    match extension.as_deref() {
        Some(ext) if STORED_ASSET_TYPES.contains(&ext) => None,
        Some(ext @ ("html" | "htm" | "xhtml" | "xml")) => Some(Issue::error(
            "asset-type",
            format!(
                "a stored theme may not hold a .{ext} asset: it would be served as a page on \
                 the site's own origin"
            ),
        )),
        Some(ext) => Some(Issue::error(
            "asset-type",
            format!(
                "a stored theme may not hold a .{ext} asset (allowed: {})",
                STORED_ASSET_TYPES.join(", ")
            ),
        )),
        None => Some(Issue::error(
            "asset-type",
            format!(
                "assets/{rel} has no file extension, so its type is unknown (allowed: {})",
                STORED_ASSET_TYPES.join(", ")
            ),
        )),
    }
}

/// Step 1 on a whole tree: every file's own limits, then the theme's asset count and total
/// size.
pub(super) fn check_tree(files: &ThemeFiles) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut asset_count = 0usize;
    let mut asset_bytes = 0u64;
    for path in files.paths() {
        let bytes = files.get(path).unwrap_or_default();
        issues.extend(check_file(path, bytes));
        if path.starts_with(&format!("{ASSETS_DIR}/")) {
            asset_count += 1;
            asset_bytes += bytes.len() as u64;
        }
    }
    issues.extend(check_asset_totals(asset_count, asset_bytes));
    issues
}

/// The per-theme asset limits: at most [`MAX_ASSET_FILES`] assets, totalling at most
/// [`MAX_THEME_ASSET_BYTES`]. Public so a draft write can refuse a tree past them from its
/// recorded sizes, without loading the bytes. Empty when the tree is within both.
pub fn check_asset_totals(asset_count: usize, asset_bytes: u64) -> Vec<Issue> {
    let mut issues = Vec::new();
    if asset_count > MAX_ASSET_FILES {
        issues.push(Issue::error(
            "asset-count",
            format!(
                "the theme has {asset_count} assets; a theme may have at most {MAX_ASSET_FILES}"
            ),
        ));
    }
    if asset_bytes > MAX_THEME_ASSET_BYTES {
        issues.push(Issue::error(
            "asset-total-size",
            format!(
                "the theme's assets total {asset_bytes} bytes; a theme's assets may total at \
                 most {MAX_THEME_ASSET_BYTES} bytes"
            ),
        ));
    }
    issues
}
