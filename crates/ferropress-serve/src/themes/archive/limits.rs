//! How large a theme archive may be, worked out from the theme limits (section 4.5) rather
//! than guessed, and held by construction: [`MAX_ARCHIVE_BYTES`] is the sum of what
//! [`super::unpack_theme`] admits, piece by piece, so no archive it would accept is refused
//! for its size, and a larger upload, which it would refuse anyway, is refused unread.
//!
//! An archive is three kinds of bytes, each bounded by a rule the reader enforces:
//! - **The theme's files**, as stored or compressed: each file takes at most
//!   [`compressed_allowance`] of its size, which holds every zip writer's stored or deflated
//!   form of it (a writer that takes more is refused, `zip-compression`), and the theme limits
//!   bound the sizes and the count.
//! - **The files beside the theme** (a README, `__MACOSX/` resource forks, `.DS_Store`, folder
//!   entries), which the import ignores: at most [`IGNORED_BYTES`] in all (`zip-extras`).
//! - **The zip format's own records** (headers, names, extra fields, comments, data
//!   descriptors, the central directory, the closing records, and anything else between
//!   them): at most [`ENTRY_RECORD_BYTES`] for each entry listed and [`END_RECORD_BYTES`]
//!   for the archive (`zip-records`). The entries are bounded by [`MAX_ARCHIVE_ENTRIES`] and
//!   each name by [`MAX_ARCHIVE_NAME_BYTES`] (which [`MAX_PATH_BYTES`] and a file manager's
//!   largest folder name bound in turn).

use crate::themes::assets::{MAX_ASSET_FILES, MAX_THEME_ASSET_BYTES};
use crate::themes::files::{MAX_PATH_BYTES, MAX_TEXT_FILES};
use crate::themes::gate::MAX_TEXT_FILE_BYTES;

/// The most entries (files and folders) an archive may list. A theme holds at most
/// [`MAX_ASSET_FILES`] assets and [`MAX_TEXT_FILES`] other files; this leaves room for a
/// folder entry per asset and a few files beside the tree, and bounds the work an archive can
/// ask for.
pub const MAX_ARCHIVE_ENTRIES: usize = 2 * MAX_ASSET_FILES + MAX_TEXT_FILES + 64;

/// The folder macOS's Finder adds to an archive for resource forks: never part of a theme.
pub(super) const MACOS_FORKS: &str = "__MACOSX";

/// The longest file or folder name a filesystem holds, in bytes: the most the folder at an
/// archive's top (the theme folder that was zipped) can be named.
const MAX_FOLDER_NAME_BYTES: usize = 255;

/// The prefix Finder gives the resource-fork twin of a file (`._logo.png`).
const APPLE_DOUBLE_PREFIX: &str = "._";

/// The longest entry name an archive may list, in bytes. The longest name packing an
/// admissible theme produces is a Finder resource-fork twin of its longest path:
/// `__MACOSX/<folder>/<path>` with `._` before the file name.
pub const MAX_ARCHIVE_NAME_BYTES: usize =
    MACOS_FORKS.len() + 1 + MAX_FOLDER_NAME_BYTES + 1 + MAX_PATH_BYTES + APPLE_DOUBLE_PREFIX.len();

/// The zip records one entry may take, with the longest admitted name:
/// - the local file header: 30 bytes, the name, and its extra fields;
/// - a data descriptor after the data: at most 24 bytes (its signature and ZIP64 sizes);
/// - the central directory header: 46 bytes, the name again, its extra fields, and a comment.
///
/// Each header's extra fields get 128 bytes, which holds every fixed-size field a common
/// writer adds (ZIP64 sizes and offset 32, extended timestamp 17, Info-ZIP Unix 15, NTFS
/// times 36), and room for Info-ZIP's Unicode path field, which repeats the name (9 bytes and
/// the name). An entry comment gets 255 bytes, more than any zip tool writes by default. The
/// reader holds an archive's records to this allowance for each entry it lists, so bytes a
/// writer puts elsewhere (a prefix, padding between entries) count against it too.
pub(super) const ENTRY_RECORD_BYTES: usize = {
    let extras = 128 + 9 + MAX_ARCHIVE_NAME_BYTES;
    let local = 30 + MAX_ARCHIVE_NAME_BYTES + extras;
    let descriptor = 24;
    let central = 46 + MAX_ARCHIVE_NAME_BYTES + extras + 255;
    local + descriptor + central
};

/// The archive's closing records: the end-of-central-directory record (22 bytes and a
/// comment of at most 65 535 bytes), and its ZIP64 record (56) and locator (20).
pub(super) const END_RECORD_BYTES: usize = 22 + u16::MAX as usize + 56 + 20;

/// The size Finder gives the resource-fork twin (`._name`) of a file that has only extended
/// attributes: one 4 KiB block.
const APPLE_DOUBLE_BYTES: usize = 4096;

/// The most the files beside the theme may take in an archive, as stored or compressed: a
/// Finder resource-fork twin of [`APPLE_DOUBLE_BYTES`] for every entry an archive may list,
/// which leaves room for a README or a licence beside a theme with fewer files.
pub(super) const IGNORED_BYTES: usize = MAX_ARCHIVE_ENTRIES * APPLE_DOUBLE_BYTES;

/// The most file bytes an admissible theme holds: its assets and its text files (the eight fixed
/// ones and its declared page templates).
const MAX_THEME_BYTES: usize =
    MAX_THEME_ASSET_BYTES as usize + MAX_TEXT_FILES * MAX_TEXT_FILE_BYTES;

/// The most files an admissible theme holds: its assets and its text files.
const MAX_THEME_FILES: usize = MAX_ASSET_FILES + MAX_TEXT_FILES;

/// The deflate block a writer may start for each 16 KiB of a file, and once more for the
/// file: the largest dynamic Huffman block header (its code lengths for 286 literal and 30
/// distance codes, coded in at most 7 bits each, with 19 3-bit code-length codes: under 300
/// bytes) and an empty stored block a flush adds (5 bytes).
const DEFLATE_BLOCK_BYTES: usize = 320;
const DEFLATE_BLOCK_SPAN: usize = 16 * 1024;

/// The most a zip writer may take, in the archive, for a file of `size` bytes: the size
/// itself (stored, or deflated as stored blocks, which zlib and the common zip tools fall
/// back to for bytes they cannot shrink), an eighth more (no deflate code for a literal byte
/// is longer than 9 bits, as with the fixed codes a writer may force on bytes they do not
/// suit), and a block's worth for every 16 KiB of it and for the file itself
/// ([`DEFLATE_BLOCK_BYTES`]: a writer that flushes, or starts a block, that often). A file
/// that takes more than this was packed by no zip tool, and is refused.
pub(super) const fn compressed_allowance(size: u64) -> u64 {
    let blocks = size.div_ceil(DEFLATE_BLOCK_SPAN as u64) + 1;
    size + size.div_ceil(8) + blocks * DEFLATE_BLOCK_BYTES as u64
}

/// The most the theme's files may take in an archive: [`compressed_allowance`] summed over
/// the most files with the most bytes. Each rounding up adds at most one per file, so the sum
/// of the allowances of files whose sizes add up to at most [`MAX_THEME_BYTES`] is at most
/// this.
const THEME_FILE_ALLOWANCE: usize = MAX_THEME_BYTES
    + MAX_THEME_BYTES.div_ceil(8)
    + MAX_THEME_FILES
    + (MAX_THEME_BYTES.div_ceil(DEFLATE_BLOCK_SPAN) + 2 * MAX_THEME_FILES) * DEFLATE_BLOCK_BYTES;

/// The largest archive [`super::unpack_theme`] admits (module docs): the theme's files as
/// any zip writer packs them, the files beside the theme, and the records of the most
/// entries an archive may list. A larger upload is refused before it is read.
pub const MAX_ARCHIVE_BYTES: usize = THEME_FILE_ALLOWANCE
    + IGNORED_BYTES
    + MAX_ARCHIVE_ENTRIES * ENTRY_RECORD_BYTES
    + END_RECORD_BYTES;
