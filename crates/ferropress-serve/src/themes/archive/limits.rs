//! How large a theme archive may be, worked out from the theme limits (section 4.5) rather
//! than guessed, so that every admissible theme fits whether its files are stored or
//! deflated by a writer that falls back to stored blocks for bytes it cannot shrink (zlib
//! and the common zip tools do).
//!
//! An archive is its files' bytes plus, for every entry it lists, the zip format's own
//! records. The theme limits bound both: the bytes by the asset and text-file caps, the
//! entries by [`MAX_ARCHIVE_ENTRIES`], and each entry's name by [`MAX_ARCHIVE_NAME_BYTES`]
//! (which [`MAX_PATH_BYTES`] and a file manager's largest folder name bound in turn).

use crate::themes::assets::{MAX_ASSET_FILES, MAX_THEME_ASSET_BYTES};
use crate::themes::files::{MAX_PATH_BYTES, TREE_FILES};
use crate::themes::gate::MAX_TEXT_FILE_BYTES;

/// The most entries (files and folders) an archive may list. A theme holds at most
/// [`MAX_ASSET_FILES`] assets and six other files; this leaves room for a folder entry per
/// file and a few files beside the tree, and bounds the work an archive can ask for.
pub const MAX_ARCHIVE_ENTRIES: usize = 2 * MAX_ASSET_FILES + 64;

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

/// The zip records written for one entry, with the longest admitted name:
/// - the local file header: 30 bytes, the name, and its extra fields;
/// - a data descriptor after the data: at most 24 bytes (its signature and ZIP64 sizes);
/// - the central directory header: 46 bytes, the name again, and its extra fields.
///
/// Each header's extra fields get 128 bytes, which holds every fixed-size field a common
/// writer adds (ZIP64 sizes and offset 32, extended timestamp 17, Info-ZIP Unix 15, NTFS
/// times 36), and room for Info-ZIP's Unicode path field, which repeats the name (9 bytes and
/// the name). An entry comment is left out: no file manager writes one.
const ENTRY_RECORD_BYTES: usize = {
    let extras = 128 + 9 + MAX_ARCHIVE_NAME_BYTES;
    let local = 30 + MAX_ARCHIVE_NAME_BYTES + extras;
    let descriptor = 24;
    let central = 46 + MAX_ARCHIVE_NAME_BYTES + extras;
    local + descriptor + central
};

/// The archive's closing records: the end-of-central-directory record (22 bytes and a
/// comment of at most 65 535 bytes), and its ZIP64 record (56) and locator (20).
const END_RECORD_BYTES: usize = 22 + u16::MAX as usize + 56 + 20;

/// The most file bytes an admissible theme holds: its assets and its six text files.
const MAX_THEME_BYTES: usize =
    MAX_THEME_ASSET_BYTES as usize + TREE_FILES.len() * MAX_TEXT_FILE_BYTES;

/// What deflating can add to bytes it cannot shrink (a PNG, a WOFF2): a writer that deflates
/// them anyway emits stored blocks of at most 65 535 bytes, 5 bytes of header each, and a
/// final block of its own per entry. A writer that flushes smaller blocks, or forces Huffman
/// coding on such bytes, can add more; that is not counted here, and is covered in practice
/// only by the room an actual archive leaves in the record allowance (most entries are far
/// shorter than the longest name, and far fewer than the most entries).
const DEFLATE_GROWTH_BYTES: usize =
    MAX_THEME_BYTES.div_ceil(u16::MAX as usize) * 5 + MAX_ARCHIVE_ENTRIES * 5;

/// The largest archive an admissible theme can make: its file bytes, deflated or stored,
/// and the zip records of the most entries an archive may list, each with the longest name.
/// A larger upload cannot hold an admissible theme, so it is refused before it is read.
pub const MAX_ARCHIVE_BYTES: usize = MAX_THEME_BYTES
    + DEFLATE_GROWTH_BYTES
    + MAX_ARCHIVE_ENTRIES * ENTRY_RECORD_BYTES
    + END_RECORD_BYTES;
