//! Theme folders as zip archives (`docs/design/theme-editing.md`, section 9, P3): reading an
//! uploaded archive into a theme tree ([`unpack_theme`]), safely, and writing files into an
//! archive ([`pack`]) for the export's files form.
//!
//! An uploaded archive is hostile until proven otherwise. [`unpack_theme`] refuses, before it
//! keeps a single byte:
//! - a path that could land outside the theme folder: `..` components, absolute paths, drive
//!   letters, backslashes, NUL bytes (zip-slip);
//! - symlinks and encrypted entries;
//! - more entries than any admissible theme needs, a longer entry name than packing one
//!   makes, and duplicate names;
//! - a file held in more bytes than any zip tool takes for its size, more bytes of files
//!   beside the theme than a file manager adds, and more bytes outside the files than a zip
//!   tool writes for the entries listed (with the rules above, these make the largest
//!   archive it admits a known size: [`limits`]);
//! - two files whose paths differ only in case, or a file standing where another file's
//!   folder goes, which would collide on a case-insensitive disk or in an export;
//! - a decompression bomb: each entry is read through a cap of its own limit (section 4.5),
//!   whatever size its header claims, and the asset total is counted as the bytes arrive,
//!   so no more than the limits are ever inflated.
//!
//! What it keeps is the theme tree (section 2.1): `theme.toml`, the templates and the files
//! under `assets/`, found at the top of the archive or inside one folder at its top (how
//! "Compress" in a file manager packs a folder). Anything else a folder may hold beside the
//! tree (a README, a LICENSE, `__MACOSX/` resource forks, hidden files) is ignored, as the
//! folder loader ignores it, and listed. Whether the tree is a valid theme is not judged
//! here: the validation gate does that, as for every other way a theme is stored.

mod limits;
mod pack;
mod unpack;

#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod tests;

pub use self::limits::{MAX_ARCHIVE_BYTES, MAX_ARCHIVE_ENTRIES, MAX_ARCHIVE_NAME_BYTES};
pub use self::pack::{PackError, pack};
pub use self::unpack::{ArchiveRefusal, Unpacked, unpack_theme};
