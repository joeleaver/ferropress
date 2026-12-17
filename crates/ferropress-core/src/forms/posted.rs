//! The body of a form post (`docs/design/forms.md`, 2.1 and 2.2): `name=value` pairs,
//! `application/x-www-form-urlencoded`, read strictly. It is a stranger's input, so it is
//! only ever looked up by a name the server already knows.

use std::fmt;

use percent_encoding::percent_decode_str;

use crate::block::FORM_KEYS_MAX;

/// Why a body couldn't be read as a form post.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PostedError {
    /// More than [`FORM_KEYS_MAX`] keys, repeated ones counted each time.
    #[error("a form post may hold at most {FORM_KEYS_MAX} keys")]
    TooManyKeys,
    /// The body, or a key or value once decoded, is not UTF-8.
    #[error("a form post must be valid UTF-8")]
    NotUtf8,
}

/// A form post's keys and values, decoded, in the order they came.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct PostedForm(Vec<(String, String)>);

/// Only how many keys there are: the values are a visitor's personal data, which must never
/// reach a log (`docs/design/forms.md`, 3.5).
impl fmt::Debug for PostedForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PostedForm({} keys)", self.0.len())
    }
}

impl PostedForm {
    /// Read `body`. The caller has already held it to `FORM_BODY_MAX` bytes.
    pub fn parse(body: &[u8]) -> Result<Self, PostedError> {
        let body = std::str::from_utf8(body).map_err(|_| PostedError::NotUtf8)?;
        let mut pairs = Vec::new();
        for pair in body.split('&').filter(|p| !p.is_empty()) {
            if pairs.len() == FORM_KEYS_MAX {
                return Err(PostedError::TooManyKeys);
            }
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            pairs.push((decode(name)?, decode(value)?));
        }
        Ok(Self(pairs))
    }

    /// The first value posted as `name`.
    pub fn first(&self, name: &str) -> Option<&str> {
        self.all(name).next()
    }

    /// Every value posted as `name`, in order.
    pub fn all<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> {
        self.0
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// `part` as urlencoded form data encodes it: `+` is a space, `%XX` a byte.
fn decode(part: &str) -> Result<String, PostedError> {
    let spaced = part.replace('+', " ");
    percent_decode_str(&spaced)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|_| PostedError::NotUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_are_decoded_in_order_and_repeats_are_kept() {
        let posted =
            PostedForm::parse(b"a=1+2&b=caf%C3%A9&a=%2B&&c&%66p_from=%2Fx%3Fy%3D1").unwrap();
        assert_eq!(posted.first("a"), Some("1 2"));
        assert_eq!(posted.all("a").collect::<Vec<_>>(), ["1 2", "+"]);
        assert_eq!(posted.first("b"), Some("café"));
        assert_eq!(posted.first("c"), Some(""));
        assert_eq!(posted.first("fp_from"), Some("/x?y=1"));
        assert_eq!(posted.first("d"), None);
        assert_eq!(PostedForm::parse(b"").unwrap(), PostedForm::default());
    }

    #[test]
    fn bytes_that_are_not_utf8_are_refused_raw_or_encoded() {
        for bad in [&b"a=\xff"[..], b"a=%FF", b"%C3=1", b"a=%ED%A0%80"] {
            assert_eq!(PostedForm::parse(bad), Err(PostedError::NotUtf8), "{bad:?}");
        }
    }

    #[test]
    fn keys_are_counted_repeats_included() {
        let at = vec!["a=1"; FORM_KEYS_MAX].join("&");
        assert!(PostedForm::parse(at.as_bytes()).is_ok());
        let past = format!("{at}&a=1");
        assert_eq!(
            PostedForm::parse(past.as_bytes()),
            Err(PostedError::TooManyKeys)
        );
    }

    #[test]
    fn debug_never_shows_what_was_posted() {
        let posted = PostedForm::parse(b"email=ann%40example.org").unwrap();
        assert_eq!(format!("{posted:?}"), "PostedForm(1 keys)");
    }
}
