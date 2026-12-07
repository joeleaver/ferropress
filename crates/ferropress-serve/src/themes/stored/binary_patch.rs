//! A binary file's section of an export patch, as `git diff --binary` writes it, so `git
//! apply` takes images and fonts as well as text (`docs/design/theme-editing-surface.md`,
//! section 8.1).
//!
//! The section is a `diff --git` header, the mode line of an added or deleted file, a
//! **full** `index <old>..<new>` line, then `GIT binary patch` with two `literal` hunks: the
//! new bytes (forward) and the old ones (reverse, for `git apply -R`). Each hunk is the
//! bytes zlib-deflated, then written in git's base85, one line per 52 bytes, the line's
//! length first as a letter (`A`–`Z` for 1–26, `a`–`z` for 27–52).
//!
//! `git apply` refuses a binary patch without the full index line: it checks that the file
//! it patches hashes to `<old>` and that the result hashes to `<new>`, both as git blob ids
//! (SHA-1 over `blob <size>\0` and the bytes). An absent side is the null id. So a binary
//! hunk never lands on a file that has moved on; it is refused, naming the file.

use std::io::Write as _;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use sha1::{Digest, Sha1};

use super::diff::git_quote;

/// git's base85 alphabet (`base85.c`), which differs from Ascii85 and RFC 1924's order.
const ALPHABET: &[u8; 85] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!#$%&()*+-;<=>?@^_`{|}~";

/// The most bytes one base85 line carries.
const LINE_BYTES: usize = 52;

/// The null object id: the side where a file is absent.
const NULL_ID: &str = "0000000000000000000000000000000000000000";

/// The `diff --git` section of a binary file, `None` on the side where it is absent.
pub(super) fn binary_patch(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> String {
    let (a, b) = (
        git_quote(&format!("a/{path}")),
        git_quote(&format!("b/{path}")),
    );
    let mut out = format!("diff --git {a} {b}\n");
    let old_id = old.map_or_else(|| NULL_ID.to_owned(), blob_id);
    let new_id = new.map_or_else(|| NULL_ID.to_owned(), blob_id);
    match (old, new) {
        (None, Some(_)) => {
            out.push_str(&format!("new file mode 100644\nindex {old_id}..{new_id}\n"))
        }
        (Some(_), None) => out.push_str(&format!(
            "deleted file mode 100644\nindex {old_id}..{new_id}\n"
        )),
        _ => out.push_str(&format!("index {old_id}..{new_id} 100644\n")),
    }
    out.push_str("GIT binary patch\n");
    out.push_str(&literal(new.unwrap_or_default()));
    out.push_str(&literal(old.unwrap_or_default()));
    out
}

/// The git blob id of `bytes`: hex SHA-1 over `blob <len>\0` and the bytes.
pub(super) fn blob_id(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One `literal` hunk: its inflated size, its deflated bytes in base85 lines, and the blank
/// line that ends it.
fn literal(bytes: &[u8]) -> String {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(bytes)
        .expect("deflating into memory cannot fail");
    let deflated = encoder.finish().expect("deflating into memory cannot fail");
    let mut out = format!("literal {}\n", bytes.len());
    for chunk in deflated.chunks(LINE_BYTES) {
        out.push(line_length(chunk.len()));
        out.push_str(&base85(chunk));
        out.push('\n');
    }
    out.push('\n');
    out
}

/// The letter that leads a base85 line of `len` (1 to 52) bytes.
fn line_length(len: usize) -> char {
    debug_assert!((1..=LINE_BYTES).contains(&len));
    let len = len as u8;
    if len <= 26 {
        (b'A' + len - 1) as char
    } else {
        (b'a' + len - 27) as char
    }
}

/// `bytes` in git's base85: five characters per four bytes, big-endian, the last group
/// padded with zero bytes.
fn base85(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(4) * 5);
    for group in bytes.chunks(4) {
        let mut word = [0u8; 4];
        word[..group.len()].copy_from_slice(group);
        let mut acc = u32::from_be_bytes(word);
        let mut chars = [0u8; 5];
        for slot in chars.iter_mut().rev() {
            *slot = ALPHABET[(acc % 85) as usize];
            acc /= 85;
        }
        out.extend(chars.iter().map(|&c| c as char));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use flate2::read::ZlibDecoder;

    use super::*;

    /// Decode one base85 line back to its bytes, as git's `decode_85` does.
    fn decode_line(line: &str) -> Vec<u8> {
        let (len, body) = line.split_at(1);
        let len = match len.as_bytes()[0] {
            c @ b'A'..=b'Z' => (c - b'A' + 1) as usize,
            c => (c - b'a' + 27) as usize,
        };
        let mut out = Vec::new();
        for group in body.as_bytes().chunks(5) {
            let mut acc: u32 = 0;
            for &c in group {
                let digit = ALPHABET.iter().position(|&a| a == c).unwrap() as u32;
                acc = acc * 85 + digit;
            }
            out.extend_from_slice(&acc.to_be_bytes());
        }
        out.truncate(len);
        out
    }

    /// The bytes of each `literal` hunk in `section`, in order.
    fn literals(section: &str) -> Vec<Vec<u8>> {
        let mut hunks = Vec::new();
        let mut lines = section.lines();
        while let Some(line) = lines.next() {
            let Some(size) = line.strip_prefix("literal ") else {
                continue;
            };
            let deflated: Vec<u8> = lines
                .by_ref()
                .take_while(|l| !l.is_empty())
                .flat_map(decode_line)
                .collect();
            let mut bytes = Vec::new();
            ZlibDecoder::new(&deflated[..])
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(bytes.len(), size.parse::<usize>().unwrap());
            hunks.push(bytes);
        }
        hunks
    }

    #[test]
    fn a_blob_id_is_git_hash_object() {
        // `printf 'hello\n' | git hash-object --stdin`, and the empty blob.
        assert_eq!(
            blob_id(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        assert_eq!(blob_id(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    }

    #[test]
    fn base85_matches_git() {
        // git's own `encode_85` of these bytes (t/t4012 style vectors).
        assert_eq!(base85(&[0, 0, 0, 0]), "00000");
        assert_eq!(base85(&[0xff, 0xff, 0xff, 0xff]), "|NsC0");
        assert_eq!(line_length(1), 'A');
        assert_eq!(line_length(26), 'Z');
        assert_eq!(line_length(27), 'a');
        assert_eq!(line_length(52), 'z');
    }

    #[test]
    fn an_added_file_carries_its_bytes_forward_and_nothing_back() {
        let png: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        let section = binary_patch("assets/img/logo.png", None, Some(&png));
        let id = blob_id(&png);
        assert!(
            section.starts_with(&format!(
                "diff --git a/assets/img/logo.png b/assets/img/logo.png\n\
                 new file mode 100644\nindex {NULL_ID}..{id}\nGIT binary patch\nliteral 1000\n"
            )),
            "{section}"
        );
        assert_eq!(literals(&section), [png, Vec::new()]);
        assert!(section.ends_with("\n\n"));
        assert!(
            section
                .lines()
                .all(|l| l.len() <= 1 + 65 || l.starts_with("index")),
            "no base85 line is longer than 52 bytes' worth"
        );
    }

    #[test]
    fn a_modified_and_a_deleted_file_carry_both_sides() {
        let (old, new) = (b"\x89PNG old".as_slice(), b"\x89PNG new!".as_slice());
        let modified = binary_patch("assets/a b.png", Some(old), Some(new));
        assert!(modified.contains(&format!(
            "index {}..{} 100644\n",
            blob_id(old),
            blob_id(new)
        )));
        assert_eq!(literals(&modified), [new.to_vec(), old.to_vec()]);
        let deleted = binary_patch("assets/a.woff2", Some(old), None);
        assert!(deleted.contains(&format!(
            "deleted file mode 100644\nindex {}..{NULL_ID}\n",
            blob_id(old)
        )));
        assert_eq!(literals(&deleted), [Vec::new(), old.to_vec()]);
    }
}
