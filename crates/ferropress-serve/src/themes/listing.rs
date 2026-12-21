//! A theme's `[listing]` table in `theme.toml`: how its listings (the home galley, term and date
//! archives) present their rows: the length a row's derived excerpt is cut to, and whether rows
//! show their post's terms at all:
//!
//! ```toml
//! [listing]
//! excerpt_chars = 270
//! terms = false
//! ```
//!
//! Validated at load, like every other part of the manifest: a value outside
//! [`EXCERPT_CHARS_MIN`]`..=`[`EXCERPT_CHARS_MAX`], a non-integer, a `terms` that is not a
//! boolean, or an unknown key in the table rejects the theme with a message naming it. Absent
//! `excerpt_chars` means [`EXCERPT_CHARS_DEFAULT`]. The length applies only to the excerpt
//! derived from a post's body; an excerpt the author wrote is shown whole, as WordPress's
//! `excerpt_length` does. The meta description keeps its own fixed limit.
//!
//! `terms` (default `true`) is a statement the theme makes about its own markup, read only by
//! the contract check ([`super::contract::Check::TermChips`]): `false` says listing rows show no
//! terms, as some WordPress themes' archives do, so the check holds the rows to showing none
//! instead of requiring a chip. Core hands rows their terms either way.

use serde::Deserialize;

use crate::content::{EXCERPT_CHARS_DEFAULT, EXCERPT_CHARS_MAX, EXCERPT_CHARS_MIN};

/// The `[listing]` table as written. Unknown keys are refused, so a misspelt key
/// (`excerpt_length`) fails the load rather than being silently ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawListing {
    /// Signed, so a negative value gets the range message rather than a type error.
    excerpt_chars: Option<i64>,
    /// Whether listing rows show their post's terms; absent means they do.
    terms: Option<bool>,
}

/// A theme's validated listing options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ListingOptions {
    /// The length, in characters before the ellipsis, of a row's derived excerpt.
    pub(super) excerpt_chars: usize,
    /// Whether the theme's listing rows show their post's terms (`[listing] terms`).
    pub(super) terms: bool,
}

impl Default for ListingOptions {
    fn default() -> Self {
        Self {
            excerpt_chars: EXCERPT_CHARS_DEFAULT,
            terms: true,
        }
    }
}

impl ListingOptions {
    /// Validate the manifest's `[listing]` table (`None` when it has none).
    pub(super) fn from_manifest(raw: Option<RawListing>) -> Result<Self, String> {
        let raw = raw.unwrap_or_default();
        let default = Self::default();
        let excerpt_chars = match raw.excerpt_chars {
            None => default.excerpt_chars,
            Some(chars) => usize::try_from(chars)
                .ok()
                .filter(|c| (EXCERPT_CHARS_MIN..=EXCERPT_CHARS_MAX).contains(c))
                .ok_or_else(|| {
                    format!(
                        "[listing] excerpt_chars must be between {EXCERPT_CHARS_MIN} and \
                         {EXCERPT_CHARS_MAX}, got {chars}"
                    )
                })?,
        };
        Ok(Self {
            excerpt_chars,
            terms: raw.terms.unwrap_or(default.terms),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(toml_src: &str) -> Result<ListingOptions, String> {
        #[derive(Deserialize)]
        struct Manifest {
            listing: Option<RawListing>,
        }
        let manifest: Manifest = toml::from_str(toml_src).map_err(|e| e.to_string())?;
        ListingOptions::from_manifest(manifest.listing)
    }

    #[test]
    fn absent_table_or_key_is_the_default() {
        assert_eq!(parse("").unwrap().excerpt_chars, EXCERPT_CHARS_DEFAULT);
        assert_eq!(
            parse("[listing]\n").unwrap().excerpt_chars,
            EXCERPT_CHARS_DEFAULT
        );
    }

    #[test]
    fn the_bounds_are_inclusive() {
        for chars in [EXCERPT_CHARS_MIN, 270, EXCERPT_CHARS_MAX] {
            let src = format!("[listing]\nexcerpt_chars = {chars}\n");
            assert_eq!(parse(&src).unwrap().excerpt_chars, chars);
        }
    }

    #[test]
    fn out_of_range_values_are_refused_naming_the_range() {
        for chars in [
            -1,
            0,
            EXCERPT_CHARS_MIN as i64 - 1,
            EXCERPT_CHARS_MAX as i64 + 1,
        ] {
            let err = parse(&format!("[listing]\nexcerpt_chars = {chars}\n")).unwrap_err();
            assert_eq!(
                err,
                format!(
                    "[listing] excerpt_chars must be between {EXCERPT_CHARS_MIN} and \
                     {EXCERPT_CHARS_MAX}, got {chars}"
                )
            );
        }
    }

    #[test]
    fn terms_defaults_to_shown_and_reads_either_way() {
        assert!(parse("").unwrap().terms);
        assert!(parse("[listing]\nexcerpt_chars = 270\n").unwrap().terms);
        assert!(parse("[listing]\nterms = true\n").unwrap().terms);
        let off = parse("[listing]\nterms = false\nexcerpt_chars = 270\n").unwrap();
        assert!(!off.terms);
        assert_eq!(off.excerpt_chars, 270);
        assert!(parse("[listing]\nterms = \"no\"\n").is_err());
    }

    #[test]
    fn a_non_integer_or_unknown_key_is_refused() {
        assert!(parse("[listing]\nexcerpt_chars = \"270\"\n").is_err());
        assert!(parse("[listing]\nexcerpt_chars = 270.5\n").is_err());
        let err = parse("[listing]\nexcerpt_length = 270\n").unwrap_err();
        assert!(err.contains("excerpt_length"), "{err}");
    }
}
