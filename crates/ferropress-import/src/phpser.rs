//! A reader for PHP's `serialize()` format, which WordPress uses for structured
//! meta such as `_wp_attachment_metadata` (an image's size variants).
//!
//! It reads the scalar and array forms WordPress meta is made of (`N`, `b`, `i`,
//! `d`, `s`, `a`) and refuses objects (`O`, `C`), which no meta the importer reads
//! contains, and which in PHP would instantiate classes.
//!
//! String lengths in the format count bytes. An XML round trip normalises line
//! endings (`\r\n` → `\n`), so a string from a WXR file can be shorter than its
//! stated length; when the stated length does not land on the closing `";`, the
//! reader falls back to the first `";` that is followed by what may come next in
//! the stream, as WordPress's own importer tolerates.

/// A PHP value.
#[derive(Debug, Clone, PartialEq)]
pub enum PhpValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// An array: its entries in order, keyed by integer or string.
    Array(Vec<(PhpKey, PhpValue)>),
}

/// A PHP array key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhpKey {
    Int(i64),
    Str(String),
}

impl PhpValue {
    /// The entry under string key `key`, when this is an array.
    pub fn get(&self, key: &str) -> Option<&PhpValue> {
        match self {
            PhpValue::Array(entries) => entries.iter().find_map(|(k, v)| match k {
                PhpKey::Str(s) if s == key => Some(v),
                PhpKey::Int(i) if i.to_string() == key => Some(v),
                _ => None,
            }),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            PhpValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// An integer, also from a numeric string (WordPress stores either).
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            PhpValue::Int(i) => u64::try_from(*i).ok(),
            PhpValue::Str(s) => s.trim().parse().ok(),
            PhpValue::Float(f) if *f >= 0.0 && f.fract() == 0.0 => Some(*f as u64),
            _ => None,
        }
    }

    /// The entries of an array (empty for anything else).
    pub fn entries(&self) -> &[(PhpKey, PhpValue)] {
        match self {
            PhpValue::Array(entries) => entries,
            _ => &[],
        }
    }
}

/// Why a value could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("malformed PHP-serialized value at byte {at}: {why}")]
pub struct PhpError {
    pub at: usize,
    pub why: &'static str,
}

/// Read one serialized value; trailing bytes after it are an error.
pub fn unserialize(input: &str) -> Result<PhpValue, PhpError> {
    let mut r = Reader {
        bytes: input.as_bytes(),
        pos: 0,
        depth: 0,
    };
    let value = r.value()?;
    if r.pos != r.bytes.len() && !input[r.pos..].trim().is_empty() {
        return Err(r.err("trailing data after the value"));
    }
    Ok(value)
}

/// How deeply arrays may nest; attachment metadata is three levels deep.
const MAX_DEPTH: usize = 32;

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl Reader<'_> {
    fn err(&self, why: &'static str) -> PhpError {
        PhpError { at: self.pos, why }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, b: u8, why: &'static str) -> Result<(), PhpError> {
        if self.peek() == Some(b) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(why))
        }
    }

    /// The text up to (not including) `end`, consuming `end`.
    fn until(&mut self, end: u8) -> Result<&str, PhpError> {
        let start = self.pos;
        let len = self.bytes[start..]
            .iter()
            .position(|&b| b == end)
            .ok_or_else(|| self.err("unterminated token"))?;
        self.pos = start + len + 1;
        std::str::from_utf8(&self.bytes[start..start + len]).map_err(|_| self.err("not UTF-8"))
    }

    fn int(&mut self, end: u8) -> Result<i64, PhpError> {
        let at = self.pos;
        self.until(end)?.trim().parse().map_err(|_| PhpError {
            at,
            why: "not an integer",
        })
    }

    fn value(&mut self) -> Result<PhpValue, PhpError> {
        let tag = self.peek().ok_or_else(|| self.err("unexpected end"))?;
        self.pos += 1;
        match tag {
            b'N' => {
                self.expect(b';', "expected ';' after N")?;
                Ok(PhpValue::Null)
            }
            b'b' => {
                self.expect(b':', "expected ':'")?;
                Ok(PhpValue::Bool(self.int(b';')? != 0))
            }
            b'i' => {
                self.expect(b':', "expected ':'")?;
                Ok(PhpValue::Int(self.int(b';')?))
            }
            b'd' => {
                self.expect(b':', "expected ':'")?;
                let at = self.pos;
                let raw = self.until(b';')?;
                let f = match raw {
                    "INF" => f64::INFINITY,
                    "-INF" => f64::NEG_INFINITY,
                    "NAN" => f64::NAN,
                    _ => raw.parse().map_err(|_| PhpError {
                        at,
                        why: "not a number",
                    })?,
                };
                Ok(PhpValue::Float(f))
            }
            b's' => {
                self.expect(b':', "expected ':'")?;
                let len =
                    usize::try_from(self.int(b':')?).map_err(|_| self.err("negative length"))?;
                self.expect(b'"', "expected '\"'")?;
                Ok(PhpValue::Str(self.string_body(len)?))
            }
            b'a' => {
                self.expect(b':', "expected ':'")?;
                let n = usize::try_from(self.int(b':')?).map_err(|_| self.err("negative count"))?;
                self.expect(b'{', "expected '{'")?;
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(self.err("arrays nest too deeply"));
                }
                // Each entry is at least four bytes (`i:0;N;` is six), so a count the
                // input cannot hold is refused before anything is allocated for it.
                let mut entries = Vec::with_capacity(n.min(self.bytes.len() / 4));
                for _ in 0..n {
                    let key = match self.value()? {
                        PhpValue::Int(i) => PhpKey::Int(i),
                        PhpValue::Str(s) => PhpKey::Str(s),
                        _ => return Err(self.err("an array key must be an integer or string")),
                    };
                    let value = self.value()?;
                    entries.push((key, value));
                }
                self.expect(b'}', "expected '}' closing the array")?;
                self.depth -= 1;
                Ok(PhpValue::Array(entries))
            }
            b'O' | b'C' => Err(self.err("serialized objects are not read")),
            _ => Err(self.err("unknown value type")),
        }
    }

    /// A string's bytes and the closing `";`. Exactly `len` bytes when they end on
    /// the `";`; otherwise (a string whose line endings an XML round trip changed)
    /// the shortest run ending on a `";` that is followed by the start of a value,
    /// a `}`, or the end of input.
    fn string_body(&mut self, len: usize) -> Result<String, PhpError> {
        let start = self.pos;
        let rest = &self.bytes[start..];
        let end = if rest.get(len..len + 2) == Some(b"\";") {
            len
        } else {
            (0..rest.len().saturating_sub(1))
                .find(|&i| {
                    rest[i] == b'"'
                        && rest[i + 1] == b';'
                        && matches!(
                            rest.get(i + 2),
                            None | Some(b'}' | b's' | b'i' | b'a' | b'b' | b'd' | b'N')
                        )
                })
                .ok_or_else(|| self.err("unterminated string"))?
        };
        let s = std::str::from_utf8(&rest[..end]).map_err(|_| self.err("string is not UTF-8"))?;
        self.pos = start + end + 2;
        Ok(s.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_attachment_metadata() {
        let raw = r#"a:5:{s:5:"width";i:2560;s:6:"height";i:1707;s:4:"file";s:22:"2024/03/cat-scaled.jpg";s:5:"sizes";a:1:{s:9:"thumbnail";a:4:{s:4:"file";s:15:"cat-150x150.jpg";s:5:"width";i:150;s:6:"height";i:150;s:9:"mime-type";s:10:"image/jpeg";}}s:14:"original_image";s:7:"cat.jpg";}"#;
        let v = unserialize(raw).unwrap();
        assert_eq!(v.get("width").and_then(PhpValue::as_u64), Some(2560));
        assert_eq!(
            v.get("file").and_then(PhpValue::as_str),
            Some("2024/03/cat-scaled.jpg")
        );
        let thumb = v.get("sizes").and_then(|s| s.get("thumbnail")).unwrap();
        assert_eq!(
            thumb.get("file").and_then(PhpValue::as_str),
            Some("cat-150x150.jpg")
        );
        assert_eq!(
            v.get("original_image").and_then(PhpValue::as_str),
            Some("cat.jpg")
        );
    }

    #[test]
    fn counts_string_lengths_in_bytes() {
        let v = unserialize(r#"s:5:"café";"#).unwrap();
        assert_eq!(v, PhpValue::Str("café".to_owned()));
    }

    #[test]
    fn tolerates_line_endings_an_xml_round_trip_shortened() {
        // Serialized with "\r\n" (7 bytes), read back after XML turned it into "\n".
        let v = unserialize("a:2:{s:1:\"c\";s:7:\"a\nb c d\";s:1:\"n\";i:1;}");
        let v = v.unwrap();
        assert_eq!(v.get("c").and_then(PhpValue::as_str), Some("a\nb c d"));
        assert_eq!(v.get("n").and_then(PhpValue::as_u64), Some(1));
    }

    #[test]
    fn reads_scalars() {
        assert_eq!(unserialize("N;").unwrap(), PhpValue::Null);
        assert_eq!(unserialize("b:1;").unwrap(), PhpValue::Bool(true));
        assert_eq!(unserialize("i:-4;").unwrap(), PhpValue::Int(-4));
        assert_eq!(unserialize("d:0.5;").unwrap(), PhpValue::Float(0.5));
        let v = unserialize("a:1:{i:0;s:1:\"x\";}").unwrap();
        assert_eq!(v.get("0").and_then(PhpValue::as_str), Some("x"));
    }

    #[test]
    fn refuses_objects_garbage_and_absurd_counts() {
        assert!(unserialize(r#"O:8:"stdClass":0:{}"#).is_err());
        assert!(unserialize("x").is_err());
        assert!(unserialize("i:1;junk").is_err());
        assert!(unserialize("a:99999999999:{}").is_err());
        assert!(unserialize("s:3:\"ab").is_err());
        let deep = "a:1:{i:0;".repeat(40) + "N;" + &"}".repeat(40);
        assert!(unserialize(&deep).is_err());
    }
}
