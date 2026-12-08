//! Diffs between two states of a theme (`docs/design/theme-editing.md`, section 4.1:
//! "Diff works between any two of: base, live, draft, a revision number"), or of two
//! themes (a fork and its source, `theme-editing-history.md` section 11.6), and what a
//! tree changed against its file base (the admin's "modified against base" list, and
//! each file's status in `list_theme_files`).
//!
//! A diff lists every path whose bytes differ, added, modified or deleted from `from` to
//! `to`. A text file (UTF-8 on both sides) gets a git-style unified diff, which `git
//! apply` takes from the theme folder; a binary file (an image or a font, by its type, or
//! any file that is not UTF-8 on some side) gets its old and new size and hash
//! (`docs/design/theme-editing-surface.md`, section 7.2, `diff_theme`).

use std::time::Duration;

use similar::{ChangeTag, TextDiff};

use super::StoredThemes;
use super::blobs::read_entry;
use super::error::{Result, StoredThemeError};
use super::read::At;
use super::tree::{Changes, Tree, TreeEntry};
use crate::themes::gate::is_binary_asset;

/// One side of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The tree as of `at` (live, the draft, or a revision).
    Tree(At),
    /// The file base the tree as of `at` sits on: for the draft, the base it would publish
    /// onto; for a revision, the base it was published on.
    BaseOf(At),
}

impl std::fmt::Display for Side {
    /// As a person names the side: `live`, `r3`, `the base of draft`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tree(at) => write!(f, "{at}"),
            Self::BaseOf(at) => write!(f, "the base of {at}"),
        }
    }
}

/// How a path differs from `from` to `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
}

impl FileStatus {
    /// The surface's name for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
        }
    }
}

/// What a path's diff shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDiffBody {
    /// A text file: its git-style unified diff (`diff --git a/<path> b/<path>`, the mode
    /// lines of an added or deleted file, `---`/`+++` and the hunks).
    Patch(String),
    /// A binary file (an image or a font, or a file that is not UTF-8 text on some side):
    /// sizes and hashes, `None` where absent.
    Binary {
        old_size: Option<u64>,
        new_size: Option<u64>,
        old_sha256: Option<String>,
        new_sha256: Option<String>,
    },
}

/// One changed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    pub status: FileStatus,
    pub body: FileDiffBody,
}

/// Every changed path between two states, in path order. Paths whose bytes are equal on
/// both sides are not listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeDiff {
    pub files: Vec<FileDiff>,
}

/// How long one file's diff may search for the shortest edit script. Past it the diff is
/// still correct, only less minimal, so a pathological file cannot hold a request.
const DIFF_TIMEOUT: Duration = Duration::from_secs(1);

impl StoredThemes {
    /// The diff of the theme from `from` to `to`. Any file whose bytes it needs and whose
    /// blob is missing (a crash between a base snapshot's commit and its byte write,
    /// section 11.8) is refused with `invalid_input`, naming the file.
    pub async fn diff(&self, theme_id: &str, from: Side, to: Side) -> Result<ThemeDiff> {
        self.diff_across((theme_id, from), (theme_id, to)).await
    }

    /// [`diff`](Self::diff) between states of two themes, each side naming its own theme:
    /// a fork against the revision it came from, or against that theme's live revision
    /// today (`docs/design/theme-editing-history.md`, section 11.6). Bytes are
    /// content-addressed, so files the two themes share compare equal and are not listed.
    pub async fn diff_across(
        &self,
        (from_theme, from): (&str, Side),
        (to_theme, to): (&str, Side),
    ) -> Result<ThemeDiff> {
        let old = self.tree_of(from_theme, from).await?;
        let new = self.tree_of(to_theme, to).await?;
        let changes = new.changes_from(&old);
        let mut files = Vec::new();
        for path in changes.paths() {
            let (o, n) = (old.get(&path), new.get(&path));
            let status = match (o, n) {
                (None, Some(_)) => FileStatus::Added,
                (Some(_), None) => FileStatus::Deleted,
                (Some(_), Some(_)) => FileStatus::Modified,
                (None, None) => unreachable!("a changed path is on some side"),
            };
            let old_bytes = self.bytes_of(&path, o).await?;
            let new_bytes = self.bytes_of(&path, n).await?;
            let body = file_diff_body(&path, o, n, old_bytes.as_deref(), new_bytes.as_deref());
            files.push(FileDiff { path, status, body });
        }
        Ok(ThemeDiff { files })
    }

    /// What the tree as of `at` changed against the file base it sits on: the files a
    /// person edited, added or deleted. A store-owned theme has no file base, so everything
    /// it holds counts as added.
    pub async fn changes_against_base(&self, theme_id: &str, at: At) -> Result<Changes> {
        let tree = self.tree_at(theme_id, at).await?;
        let base = self.tree_of(theme_id, Side::BaseOf(at)).await?;
        Ok(tree.changes_from(&base))
    }

    /// The tree of one side of a diff: a tree as of live, the draft or a revision, or the
    /// file base one of them sits on.
    pub async fn tree_of(&self, theme_id: &str, side: Side) -> Result<Tree> {
        match side {
            Side::Tree(at) => self.tree_at(theme_id, at).await,
            Side::BaseOf(at) => {
                let base_hash = self.base_hash_at(theme_id, at).await?;
                self.base_tree(theme_id, &base_hash).await
            }
        }
    }

    /// The file base the tree as of `at` sits on.
    pub(super) async fn base_hash_at(&self, theme_id: &str, at: At) -> Result<String> {
        Ok(match at {
            At::Draft => self
                .draft(theme_id)
                .await?
                .ok_or_else(|| {
                    StoredThemeError::NotFound(format!("theme {theme_id} has no draft"))
                })?
                .publish_base()
                .to_owned(),
            At::Live => {
                let state = self.state(theme_id).await?.ok_or_else(|| {
                    StoredThemeError::NotFound(format!("theme {theme_id} has no stored revisions"))
                })?;
                self.revision(theme_id, state.live).await?.base_hash
            }
            At::Revision(n) => self.revision(theme_id, n).await?.base_hash,
        })
    }

    /// The tree of file base `base_hash` of the theme: empty for `""` (a store-owned
    /// theme has none), else its recorded snapshot. A base the site never recorded is a
    /// store fault: every revision and draft names a recorded base.
    pub(super) async fn base_tree(&self, theme_id: &str, base_hash: &str) -> Result<Tree> {
        if base_hash.is_empty() {
            return Ok(Tree::new());
        }
        match self.base(base_hash).await? {
            Some(base) if base.theme_id == theme_id => Ok(base.tree),
            Some(base) => Err(StoredThemeError::corrupt(format!(
                "file base {base_hash} named by {theme_id} is recorded for {}",
                base.theme_id
            ))),
            None => Err(StoredThemeError::corrupt(format!(
                "file base {base_hash} of {theme_id} is not recorded"
            ))),
        }
    }

    pub(super) async fn bytes_of(
        &self,
        path: &str,
        entry: Option<&TreeEntry>,
    ) -> Result<Option<Vec<u8>>> {
        match entry {
            Some(entry) => Ok(Some(read_entry(self.blobs.as_ref(), path, entry).await?)),
            None => Ok(None),
        }
    }
}

/// Whether `path` is diffed as a binary file: an image or a font by its type (whatever its
/// bytes happen to be), or a file that is not UTF-8 text on some side present.
pub(super) fn is_binary(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> bool {
    is_binary_asset(path)
        || [old, new]
            .into_iter()
            .flatten()
            .any(|b| std::str::from_utf8(b).is_err())
}

/// The body of one changed path's diff: a patch for a text file, else sizes and hashes
/// ([`is_binary`]).
pub(super) fn file_diff_body(
    path: &str,
    old: Option<&TreeEntry>,
    new: Option<&TreeEntry>,
    old_bytes: Option<&[u8]>,
    new_bytes: Option<&[u8]>,
) -> FileDiffBody {
    if is_binary(path, old_bytes, new_bytes) {
        return FileDiffBody::Binary {
            old_size: old.map(|e| e.size),
            new_size: new.map(|e| e.size),
            old_sha256: old.map(|e| e.sha256.clone()),
            new_sha256: new.map(|e| e.sha256.clone()),
        };
    }
    FileDiffBody::Patch(unified_patch(path, as_text(old_bytes), as_text(new_bytes)))
}

/// A side of a file that is not [`is_binary`], as text.
pub(super) fn as_text(bytes: Option<&[u8]>) -> Option<&str> {
    bytes.map(|b| std::str::from_utf8(b).expect("not binary: every side present is UTF-8"))
}

/// A git-style unified diff of one text file, `None` on the side where it is absent.
///
/// Paths are written as git writes them, so `git apply` reads them back: quoted C-style
/// when they hold a byte git quotes (a control character, `"`, `\`, or non-ASCII), and
/// followed by a tab on the `---`/`+++` lines when they hold a space. A file whose text did
/// not change (an empty file added or deleted) has no `---`/`+++` lines or hunks, as in git.
pub fn unified_patch(path: &str, old: Option<&str>, new: Option<&str>) -> String {
    let (a, b) = (
        git_quote(&format!("a/{path}")),
        git_quote(&format!("b/{path}")),
    );
    let mut out = format!("diff --git {a} {b}\n");
    match (old, new) {
        (None, Some(_)) => out.push_str("new file mode 100644\n"),
        (Some(_), None) => out.push_str("deleted file mode 100644\n"),
        _ => {}
    }
    let hunks = unified_hunks(old.unwrap_or(""), new.unwrap_or(""));
    if hunks.is_empty() {
        return out;
    }
    let tab = if path.contains(' ') { "\t" } else { "" };
    let from = old.map_or_else(|| "/dev/null".to_owned(), |_| a.clone());
    let to = new.map_or_else(|| "/dev/null".to_owned(), |_| b.clone());
    let (from_tab, to_tab) = (
        if old.is_some() { tab } else { "" },
        if new.is_some() { tab } else { "" },
    );
    out.push_str(&format!("--- {from}{from_tab}\n+++ {to}{to_tab}\n{hunks}"));
    out
}

/// The hunks of a unified diff from `old` to `new` with three lines of context, as `git
/// diff` writes them: lines end at `\n` only (a lone `\r` stays inside its line, as in git),
/// and a last line with no `\n` is followed by `\ No newline at end of file`. Empty when
/// the texts are equal.
fn unified_hunks(old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let diff = TextDiff::configure()
        .timeout(DIFF_TIMEOUT)
        .diff_slices(&old_lines, &new_lines);
    let mut out = String::new();
    for group in diff.grouped_ops(3) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old_range = first.old_range().start..last.old_range().end;
        let new_range = first.new_range().start..last.new_range().end;
        out.push_str(&format!(
            "@@ -{} +{} @@\n",
            hunk_range(old_range.start, old_range.len()),
            hunk_range(new_range.start, new_range.len())
        ));
        for op in &group {
            for change in diff.iter_changes(op) {
                let marker = match change.tag() {
                    ChangeTag::Equal => ' ',
                    ChangeTag::Delete => '-',
                    ChangeTag::Insert => '+',
                };
                let line = change.value();
                out.push(marker);
                out.push_str(line);
                if !line.ends_with('\n') {
                    out.push_str("\n\\ No newline at end of file\n");
                }
            }
        }
    }
    out
}

/// One side of a hunk header: `start,len` with `start` counted from 1, `,len` left out when
/// it is 1, and `start` the line before the hunk when `len` is 0 (as GNU diff and git write
/// it).
fn hunk_range(start: usize, len: usize) -> String {
    match len {
        0 => format!("{start},0"),
        1 => format!("{}", start + 1),
        _ => format!("{},{len}", start + 1),
    }
}

/// `name` as git writes a path in a diff header (`quote_c_style`, with git's default
/// `core.quotePath`): as is, unless it holds a control character, `"`, `\` or a non-ASCII
/// byte, when it is double-quoted with those escaped (non-ASCII and other control bytes
/// as three-digit octal).
pub(super) fn git_quote(name: &str) -> String {
    let needs = name
        .bytes()
        .any(|b| b < 0x20 || b == b'"' || b == b'\\' || b >= 0x7f);
    if !needs {
        return name.to_owned();
    }
    let mut out = String::from("\"");
    for b in name.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            0x07 => out.push_str("\\a"),
            0x08 => out.push_str("\\b"),
            0x0b => out.push_str("\\v"),
            0x0c => out.push_str("\\f"),
            b if !(0x20..0x7f).contains(&b) => out.push_str(&format!("\\{b:03o}")),
            b => out.push(b as char),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_line_is_one_hunk_with_git_headers() {
        let patch = unified_patch("base.html", Some("a\nb\nc\n"), Some("a\nB\nc\n"));
        assert_eq!(
            patch,
            "diff --git a/base.html b/base.html\n--- a/base.html\n+++ b/base.html\n\
             @@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n"
        );
    }

    #[test]
    fn an_added_and_a_deleted_file_diff_against_dev_null() {
        let added = unified_patch("x.css", None, Some("a {}\n"));
        assert_eq!(
            added,
            "diff --git a/x.css b/x.css\nnew file mode 100644\n--- /dev/null\n+++ b/x.css\n\
             @@ -0,0 +1 @@\n+a {}\n"
        );
        let deleted = unified_patch("x.css", Some("a {}\n"), None);
        assert_eq!(
            deleted,
            "diff --git a/x.css b/x.css\ndeleted file mode 100644\n--- a/x.css\n+++ /dev/null\n\
             @@ -1 +0,0 @@\n-a {}\n"
        );
    }

    #[test]
    fn a_lone_carriage_return_stays_inside_its_line() {
        let patch = unified_patch("cr.css", Some("a\rb\n"), Some("a\rc\n"));
        assert_eq!(
            patch,
            "diff --git a/cr.css b/cr.css\n--- a/cr.css\n+++ b/cr.css\n\
             @@ -1 +1 @@\n-a\rb\n+a\rc\n"
        );
        let crlf = unified_patch("w.css", Some("a\r\nb\r\n"), Some("a\r\nc\r\n"));
        assert!(
            crlf.ends_with("@@ -1,2 +1,2 @@\n a\r\n-b\r\n+c\r\n"),
            "{crlf:?}"
        );
    }

    #[test]
    fn a_missing_final_newline_is_marked() {
        let patch = unified_patch("t.txt", Some("a"), Some("b"));
        assert!(patch.contains("\\ No newline at end of file"), "{patch}");
    }

    #[test]
    fn paths_are_written_as_git_writes_them() {
        let spaced = unified_patch("assets/my file.css", Some("a\n"), Some("b\n"));
        assert!(
            spaced.starts_with(
                "diff --git a/assets/my file.css b/assets/my file.css\n\
                 --- a/assets/my file.css\t\n+++ b/assets/my file.css\t\n@@"
            ),
            "{spaced}"
        );
        let quoted = unified_patch("assets/caf\u{e9} \"x\".css", None, Some("a\n"));
        assert!(
            quoted.starts_with(
                "diff --git \"a/assets/caf\\303\\251 \\\"x\\\".css\" \
                 \"b/assets/caf\\303\\251 \\\"x\\\".css\"\nnew file mode 100644\n\
                 --- /dev/null\n+++ \"b/assets/caf\\303\\251 \\\"x\\\".css\"\t\n"
            ),
            "{quoted}"
        );
    }

    #[test]
    fn an_empty_file_added_has_no_hunks() {
        assert_eq!(
            unified_patch("e.css", None, Some("")),
            "diff --git a/e.css b/e.css\nnew file mode 100644\n"
        );
    }

    #[test]
    fn a_non_utf8_side_is_binary() {
        let old = TreeEntry::of(b"text");
        let new = TreeEntry::of(&[0xff, 0x00]);
        let body = file_diff_body(
            "logo.png",
            Some(&old),
            Some(&new),
            Some(b"text"),
            Some(&[0xff, 0x00]),
        );
        assert_eq!(
            body,
            FileDiffBody::Binary {
                old_size: Some(4),
                new_size: Some(2),
                old_sha256: Some(old.sha256.clone()),
                new_sha256: Some(new.sha256.clone()),
            }
        );
    }

    #[test]
    fn an_image_or_a_font_is_binary_whatever_its_bytes() {
        // Bytes that happen to be valid UTF-8 are still an image's bytes.
        let (old, new) = (TreeEntry::of(b"GIF89a"), TreeEntry::of(b"GIF89b"));
        for path in ["assets/img/dot.gif", "assets/fonts/a.WOFF2"] {
            let body = file_diff_body(
                path,
                Some(&old),
                Some(&new),
                Some(b"GIF89a"),
                Some(b"GIF89b"),
            );
            assert!(matches!(body, FileDiffBody::Binary { .. }), "{path}");
        }
        let svg = file_diff_body(
            "assets/img/a.svg",
            Some(&old),
            Some(&new),
            Some(b"GIF89a"),
            Some(b"GIF89b"),
        );
        assert!(matches!(svg, FileDiffBody::Patch(_)), "an SVG is text");
    }
}
