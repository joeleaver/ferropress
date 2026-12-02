//! The on-disk format of a versioned cell.
//!
//! A cell file is a fixed header followed by the cell's bytes:
//!
//! ```text
//! MAGIC (16 bytes) | version (u128, big-endian, 16 bytes) | kind (1 byte) | bytes
//! ```
//!
//! `kind` is [`KIND_BYTES`] or [`KIND_TOMBSTONE`] (a tombstone carries no bytes). One file per
//! cell means a cell's version and bytes change together, in one atomic rename: there is no
//! window where a version describes bytes it was not written with. The file is written and
//! `fsync`ed before that rename, and its directory after it (see `fsio`), so there is no crash
//! point where it does either, or where the cell is empty or torn.
//!
//! A file that does not start with [`MAGIC`] is a plain blob, which the port reads as a cell
//! at [`CellVersion::ZERO`]. A plain `put` whose bytes happen to start with [`MAGIC`] is
//! stored as such a cell, so it reads back byte for byte and is never mistaken for a header.

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::ports::{CellVersion, CellWrite};

/// Marks a cell file. The leading NUL keeps it from being the start of any text format
/// (JSON, HTML, XML) the cache stores.
pub(crate) const MAGIC: [u8; 16] = *b"\0ferropress-cell";

/// The length of the header in front of a cell's bytes.
pub(crate) const HEADER_LEN: usize = MAGIC.len() + 16 + 1;

const KIND_BYTES: u8 = 1;
const KIND_TOMBSTONE: u8 = 0;

/// What a file's leading bytes say it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Header {
    /// A plain blob: no header, read as bytes at [`CellVersion::ZERO`].
    Plain,
    /// A cell holding bytes after the header.
    Bytes(CellVersion),
    /// A tombstoned cell.
    Tombstone(CellVersion),
}

impl Header {
    /// The version the port gives this file.
    pub(crate) fn version(self) -> CellVersion {
        match self {
            Header::Plain => CellVersion::ZERO,
            Header::Bytes(v) | Header::Tombstone(v) => v,
        }
    }

    pub(crate) fn is_tombstone(self) -> bool {
        matches!(self, Header::Tombstone(_))
    }

    /// The number of leading bytes that are header, not the blob's own bytes.
    fn len(self) -> usize {
        match self {
            Header::Plain => 0,
            Header::Bytes(_) | Header::Tombstone(_) => HEADER_LEN,
        }
    }
}

/// Parse the header at the start of `prefix`, which holds at least the first
/// [`HEADER_LEN`] bytes of the file (or the whole file, if shorter).
pub(crate) fn parse_header(prefix: &[u8]) -> CoreResult<Header> {
    if !prefix.starts_with(&MAGIC) {
        return Ok(Header::Plain);
    }
    if prefix.len() < HEADER_LEN {
        return Err(CoreError::Store(
            "blob cell is shorter than its header".into(),
        ));
    }
    let mut version = [0u8; 16];
    version.copy_from_slice(&prefix[MAGIC.len()..MAGIC.len() + 16]);
    let version = CellVersion(u128::from_be_bytes(version));
    match prefix[HEADER_LEN - 1] {
        KIND_BYTES => Ok(Header::Bytes(version)),
        KIND_TOMBSTONE => Ok(Header::Tombstone(version)),
        other => Err(CoreError::Store(format!(
            "blob cell has unknown kind byte {other}"
        ))),
    }
}

/// A whole file's contents as the port reads them: the blob's bytes, or `None` for a
/// tombstone.
pub(crate) fn decode(mut file: Vec<u8>) -> CoreResult<Option<Vec<u8>>> {
    let header = parse_header(&file)?;
    if header.is_tombstone() {
        return Ok(None);
    }
    file.drain(..header.len());
    Ok(Some(file))
}

/// The file contents for a cell written at `version`.
pub(crate) fn encode(version: CellVersion, write: CellWrite) -> Vec<u8> {
    let (kind, bytes) = match write {
        CellWrite::Bytes(bytes) => (KIND_BYTES, bytes),
        CellWrite::Tombstone => (KIND_TOMBSTONE, Vec::new()),
    };
    let mut out = Vec::with_capacity(HEADER_LEN + bytes.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&version.0.to_be_bytes());
    out.push(kind);
    out.extend_from_slice(&bytes);
    out
}

/// The file contents for a plain `put`: the bytes as they are, unless they could be read as
/// a header, in which case they are stored as a cell at [`CellVersion::ZERO`].
pub(crate) fn encode_plain(bytes: Vec<u8>) -> Vec<u8> {
    if bytes.starts_with(&MAGIC) {
        encode(CellVersion::ZERO, CellWrite::Bytes(bytes))
    } else {
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_round_trips_its_version_and_bytes() {
        let file = encode(CellVersion(7 << 64 | 3), CellWrite::Bytes(b"body".to_vec()));
        assert_eq!(
            parse_header(&file).unwrap(),
            Header::Bytes(CellVersion(7 << 64 | 3))
        );
        assert_eq!(decode(file).unwrap(), Some(b"body".to_vec()));
    }

    #[test]
    fn a_tombstone_decodes_as_absent() {
        let file = encode(CellVersion(9), CellWrite::Tombstone);
        assert_eq!(
            parse_header(&file).unwrap(),
            Header::Tombstone(CellVersion(9))
        );
        assert_eq!(decode(file).unwrap(), None);
    }

    #[test]
    fn plain_bytes_are_version_zero_and_unchanged() {
        let file = encode_plain(b"{\"json\":true}".to_vec());
        assert_eq!(file, b"{\"json\":true}");
        assert_eq!(parse_header(&file).unwrap().version(), CellVersion::ZERO);
        assert_eq!(decode(file).unwrap(), Some(b"{\"json\":true}".to_vec()));
    }

    #[test]
    fn plain_bytes_that_look_like_a_header_survive_a_round_trip() {
        let mut tricky = MAGIC.to_vec();
        tricky.extend_from_slice(&[0u8; 17]);
        let file = encode_plain(tricky.clone());
        assert_eq!(
            parse_header(&file).unwrap(),
            Header::Bytes(CellVersion::ZERO)
        );
        assert_eq!(decode(file).unwrap(), Some(tricky));
    }

    #[test]
    fn a_truncated_or_unknown_header_is_an_error() {
        assert!(parse_header(&MAGIC).is_err());
        let mut bad = encode(CellVersion(1), CellWrite::Tombstone);
        bad[HEADER_LEN - 1] = 9;
        assert!(parse_header(&bad).is_err());
    }
}
