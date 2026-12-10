//! Legacy URL aliases for media: the old paths a media item used to be served at.
//!
//! A site moved onto Ferropress keeps links to its old upload URLs out in the world
//! (`/wp-content/uploads/2016/06/photo.jpg`, and each size variant such as
//! `photo-300x200.jpg`). Each such path can be recorded as an alias of the media item that
//! now holds those bytes, and a request for it is answered with a `301` to the item's
//! current URL ([`media_url`](crate::media_url)). Nothing here knows about any particular
//! source system: an importer writes every old path it wants kept, variants included,
//! explicitly.
//!
//! ## Storage
//!
//! One [`MEDIA_ALIAS_TYPE`] row per path: `path` (`@unique`, so one path names one media
//! item, and looking a path up is an index hit) and a `media` relation to the item
//! (`@on_delete(cascade)`: deleting the item deletes its aliases). `Media.aliases` is its
//! `@inverse`, so an item's aliases are read through the reverse-edge index, never by a
//! scan. An alias moves to another item by deleting its row and creating a new one (what
//! the admin API does); the live serving table is kept from the change feed, which reports
//! row changes, not a re-pointed `media` link.
//!
//! ## The form a path is written in
//!
//! The escaped form every redirect path is written in ([`crate::redirects`], "The one form a
//! path is written in"): typed text is decoded once, normalized (one leading `/`, no
//! trailing `/`) and written with `%`, `?`, `#`, whitespace and control characters escaped.
//! A request path is keyed with [`lookup_key`](crate::redirects::lookup_key), exactly as the
//! redirect table keys it, so the two can never disagree about what path a request is for.
//! A row written straight into the store, not through the admin API or MCP, must already be
//! in this form ([`validate_alias`] gives it), or requests will never match it.
//!
//! ## Precedence (what an alias never shadows)
//!
//! A request reaches the alias table only when nothing else answers it. In order:
//!
//! 1. the site's explicit routes (media URLs `/media/<token>`, feeds, sitemap, the admin,
//!    the APIs);
//! 2. the front page, live term archives, and the feeds the page fallback claims (the
//!    comments feed, a live term archive's feed);
//! 3. a `Redirect` row from the path;
//! 4. a published post or page at the path, or a date archive (`/2016/06`, when date
//!    archives are on and the period has published posts);
//! 5. a media alias: `301` to the media item's current URL;
//! 6. otherwise the site's not-found page.
//!
//! The admin API also refuses to record an alias that one of 1–4 holds when it is written
//! (it would never be served; a draft at the path counts, since publishing it would hide the
//! alias), but serving order is what guarantees it: content or a
//! redirect created at an aliased path later simply wins, and the alias stays dormant.

use std::collections::BTreeSet;

use crate::input::InvalidInput;
use crate::redirects::{check_length, has_web_scheme, local_path};

/// The field key the validators name in an [`InvalidInput`].
pub const ALIASES_FIELD: &str = "aliases";

/// The most aliases one media item may carry. An image with every size variant a
/// typical upload pipeline wrote is a few dozen paths; this leaves room for several
/// historical locations of each without letting one request write an unbounded set.
pub const MAX_ALIASES_PER_MEDIA: usize = 200;

/// The refusal for an alias path another media item already holds.
pub const ALIAS_TAKEN: &str = "another media item already has this old path";

/// Check one alias path and return it in the escaped form it is stored in. It must be a
/// local absolute path (`/uploads/photo.jpg`), not the site root, with no query, fragment,
/// whitespace, empty segment or `.`/`..` segment. Escapes are decoded once, so
/// `/caf%C3%A9.jpg` and `/café.jpg` are the same alias.
pub fn validate_alias(raw: &str) -> Result<String, InvalidInput> {
    let err = |m: String| InvalidInput::new(ALIASES_FIELD, m);
    let s = raw.trim();
    if s.is_empty() {
        return Err(err("an old path can't be empty".to_owned()));
    }
    check_length(ALIASES_FIELD, s)?;
    if has_web_scheme(s) {
        return Err(err(format!(
            "{s}: enter only the path, starting with / (this site's own address is implied)"
        )));
    }
    if s.contains(['?', '#']) {
        return Err(err(format!(
            "{s}: an old path is matched on the path only: remove the ?query or #fragment"
        )));
    }
    let path = local_path(ALIASES_FIELD, s)
        .map_err(|e| InvalidInput::new(ALIASES_FIELD, format!("{s}: {}", e.message)))?;
    if path == "/" {
        return Err(err("the home page can't be an old media path".to_owned()));
    }
    Ok(path)
}

/// Check a whole set of alias paths for one media item: each through
/// [`validate_alias`], then duplicates (after normalization) folded into one, and at most
/// [`MAX_ALIASES_PER_MEDIA`] kept. Returned sorted, so a set reads the same however it was
/// typed.
pub fn validate_alias_set<S: AsRef<str>>(raw: &[S]) -> Result<Vec<String>, InvalidInput> {
    let mut set = BTreeSet::new();
    for path in raw {
        set.insert(validate_alias(path.as_ref())?);
    }
    if set.len() > MAX_ALIASES_PER_MEDIA {
        return Err(InvalidInput::new(
            ALIASES_FIELD,
            format!(
                "at most {MAX_ALIASES_PER_MEDIA} old paths per media item ({} given)",
                set.len()
            ),
        ));
    }
    Ok(set.into_iter().collect())
}

/// Split text typed one path per line (the admin's edit box) into the paths it holds,
/// skipping blank lines.
pub fn paths_from_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redirects::lookup_key;

    #[test]
    fn a_plain_upload_path_is_kept_as_typed() {
        assert_eq!(
            validate_alias("/wp-content/uploads/2016/06/photo-300x200.jpg").unwrap(),
            "/wp-content/uploads/2016/06/photo-300x200.jpg"
        );
    }

    #[test]
    fn paths_are_normalized_like_redirect_sources() {
        assert_eq!(
            validate_alias(" uploads/a.jpg/ ").unwrap_err().field,
            ALIASES_FIELD
        );
        assert_eq!(validate_alias("/uploads/a.jpg/").unwrap(), "/uploads/a.jpg");
        assert_eq!(validate_alias("/caf%C3%A9.jpg").unwrap(), "/café.jpg");
        assert_eq!(validate_alias("/a%2541.jpg").unwrap(), "/a%2541.jpg");
        assert_eq!(
            validate_alias("/my%20photo.jpg").unwrap(),
            "/my%20photo.jpg"
        );
        // A request's `%2F` is never a `/`, so an old path typed with one is refused.
        assert_eq!(
            validate_alias("/uploads%2Fa.jpg").unwrap_err().field,
            ALIASES_FIELD
        );
    }

    #[test]
    fn a_stored_alias_is_found_by_the_request_for_it() {
        for typed in [
            "/caf%C3%A9.jpg",
            "/my%20photo.jpg",
            "/a%2541.jpg",
            "/x/y.png",
        ] {
            let stored = validate_alias(typed).unwrap();
            // The browser sends the path percent-encoded (and maybe with a trailing slash).
            assert_eq!(
                lookup_key(typed).as_deref(),
                Some(stored.as_str()),
                "{typed}"
            );
            assert_eq!(
                lookup_key(&format!("{typed}/")).as_deref(),
                Some(stored.as_str())
            );
        }
    }

    #[test]
    fn bad_paths_are_refused_naming_the_field() {
        for bad in [
            "",
            "   ",
            "/",
            "https://old.example/uploads/a.jpg",
            "uploads/a.jpg",
            "//cdn/a.jpg",
            "/a.jpg?ver=2",
            "/a.jpg#x",
            "/a b.jpg",
            "/a//b.jpg",
            "/a/../b.jpg",
            "/%FF.jpg",
        ] {
            let err = validate_alias(bad).unwrap_err();
            assert_eq!(err.field, ALIASES_FIELD, "{bad}");
        }
        let long = format!("/{}", "a".repeat(crate::redirects::MAX_REDIRECT_CHARS));
        assert!(validate_alias(&long).is_err());
    }

    #[test]
    fn a_refusal_names_the_offending_path() {
        let err = validate_alias("/a.jpg?ver=2").unwrap_err();
        assert!(err.message.contains("/a.jpg?ver=2"), "{}", err.message);
    }

    #[test]
    fn a_set_is_deduplicated_and_sorted() {
        let set = validate_alias_set(&["/b.jpg", "/a.jpg/", "/a.jpg", "a.jpg"]);
        assert!(set.is_err(), "a relative path is refused");
        let set =
            validate_alias_set(&["/b.jpg", "/a.jpg/", "/a.jpg", "/caf%C3%A9.jpg", "/café.jpg"])
                .unwrap();
        assert_eq!(set, ["/a.jpg", "/b.jpg", "/café.jpg"]);
        assert!(validate_alias_set::<&str>(&[]).unwrap().is_empty());
    }

    #[test]
    fn a_set_is_capped() {
        let ok: Vec<String> = (0..MAX_ALIASES_PER_MEDIA)
            .map(|i| format!("/p/{i}.jpg"))
            .collect();
        assert_eq!(
            validate_alias_set(&ok).unwrap().len(),
            MAX_ALIASES_PER_MEDIA
        );
        let mut over = ok;
        over.push("/p/extra.jpg".to_owned());
        assert_eq!(validate_alias_set(&over).unwrap_err().field, ALIASES_FIELD);
    }

    #[test]
    fn lines_split_into_paths() {
        assert_eq!(
            paths_from_lines("/a.jpg\n\n  /b.jpg  \r\n"),
            ["/a.jpg", "/b.jpg"]
        );
    }
}
