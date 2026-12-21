//! WordPress ID links on an imported site: `/?p=42`, `/?page_id=7`, `/?attachment_id=20`,
//! `/?cat=3` and `/?author=2` answer 301 to the current URL of what the import made of that
//! item (`docs/import.md`, *ID links*). An author's is its archive, so an author without one
//! (archives off, or no published posts) is a 404.
//!
//! Only a request for the site root whose query names a WordPress ID is looked at, and only
//! on a site that holds a WordPress import; every other request goes on as if this module
//! were not here. The lookup reads the in-memory tables the regen loop keeps
//! ([`ferropress_serve::ImportedLinks`], the content index, the taxonomy set), plus, for an
//! attachment, reads by id of the image and of what uses it.
//!
//! An ID that leads nowhere public is the site's ordinary 404, the same for one that never
//! existed and for a draft's, so the answer says nothing about which it was. An image is
//! public here when a published post or page uses it: its own URL is unguessable
//! ([`crate::media`]), and counting through IDs must not hand out a private post's images.

use std::borrow::Cow;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::Edge;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{
    MEDIA_TYPE, MEDIA_USAGE_TYPE, PAGE_TYPE, POST_TYPE, encode_path, is_media_token, media_url,
};
use ferropress_serve::{ContentIndex, ImportedTarget, author_archive_url};

use crate::{AppState, error_pages};

/// The parameters that name a WordPress ID, the one that decides first when a link carries
/// several.
const ID_PARAMS: [&str; 5] = ["p", "page_id", "attachment_id", "cat", "author"];
/// Parameters about the ID rather than the visit, so never carried to the target (as
/// WordPress drops them): the IDs themselves and the type WordPress writes beside one.
const DROPPED: [&str; 6] = [
    "p",
    "page_id",
    "attachment_id",
    "cat",
    "author",
    "post_type",
];

/// Which of WordPress's ID sequences an ID is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdKind {
    /// A post's, page's or attachment's: they share one sequence.
    Item,
    Category,
    Author,
}

/// A query that names a WordPress ID.
#[derive(Debug, PartialEq, Eq)]
struct IdLink {
    kind: IdKind,
    /// `None` for a number too large to be anyone's ID.
    id: Option<u64>,
    /// The other parameters, as they came.
    rest: String,
}

/// Answer a request for the site root with `query`, or `None` when it is no ID link.
pub(crate) async fn respond(state: &AppState, query: &str) -> Option<Response> {
    let link = parse(query)?;
    if state.imported_links.is_empty() {
        return None;
    }
    let mut response = match target_url(state, &link).await {
        Ok(Some(mut to)) => {
            if !link.rest.is_empty() {
                to = format!("{to}?{}", link.rest);
            }
            (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, to)]).into_response()
        }
        Ok(None) => error_pages::page_not_found(state, "/").await,
        Err(e) => {
            tracing::error!(id = link.id, error = %e, "resolving a WordPress ID link failed");
            error_pages::page_server_error(state)
        }
    };
    // Never stored: the target's URL can change, and a cache that leaves the query out of its
    // key would otherwise hand this answer to a visitor asking for the front page.
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Some(response)
}

/// The current public URL of what the link names, `None` when nothing it names is public.
async fn target_url(state: &AppState, link: &IdLink) -> Result<Option<String>> {
    let Some(id) = link.id else {
        return Ok(None);
    };
    let settings = state.settings.current();
    let candidates = match link.kind {
        IdKind::Item => state.imported_links.item(id, &settings.url),
        IdKind::Category => state.imported_links.category(id, &settings.url),
        IdKind::Author => state.imported_links.author(id, &settings.url),
    };
    for target in candidates {
        let index = state.content_index.current();
        let front = settings.front_page_id;
        let url = match target {
            ImportedTarget::Post(id) => index.canonical_href(POST_TYPE, id, front),
            ImportedTarget::Page(id) => index.canonical_href(PAGE_TYPE, id, front),
            ImportedTarget::Term(id) => state.taxonomies.current().archive_href(id),
            ImportedTarget::Media(id) => public_media_url(state, &index, id).await?,
            ImportedTarget::User(id) => {
                // Already encoded for sending.
                let authors = state.authors.current();
                if let Some(url) = author_archive_url(&settings, &authors, &index, id) {
                    return Ok(Some(url));
                }
                None
            }
        };
        if let Some(url) = url {
            return Ok(Some(encode_path(&url)));
        }
    }
    Ok(None)
}

/// The own URL of media item `id` (where the import sends an attachment's old page), when a
/// published post or page uses it.
async fn public_media_url(
    state: &AppState,
    index: &ContentIndex,
    id: u64,
) -> Result<Option<String>> {
    let item = match state
        .store
        .get(&TypeName::from(MEDIA_TYPE), ObjectId(id))
        .await
    {
        Ok(item) => item,
        Err(CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    let url = match item.get("uuid") {
        Some(Value::String(token)) if is_media_token(token) => media_url(token),
        _ => return Ok(None),
    };
    Ok(shown_publicly(state, index, id).await?.then_some(url))
}

/// Whether a published post or page uses media item `id`, as its featured image or in its
/// own content (`ferropress_core::media_usage`): at most four reads, all about this one item.
async fn shown_publicly(state: &AppState, index: &ContentIndex, id: u64) -> Result<bool> {
    let published = |type_name: &str, holder: &ObjectId| {
        if type_name == PAGE_TYPE {
            index.page(holder.0).is_some()
        } else {
            index.post(holder.0).is_some()
        }
    };
    for (type_name, field) in [
        (POST_TYPE, "featured_by_posts"),
        (PAGE_TYPE, "featured_by_pages"),
    ] {
        let holders = links_to(state, id, field).await?;
        if holders.iter().any(|holder| published(type_name, holder)) {
            return Ok(true);
        }
    }
    // A set says whose it is by its key. One still pending (its holder is being created) names
    // nobody yet, so its holder counts from the moment the set is renamed.
    let sets = links_to(state, id, "used_in").await?;
    let usage = TypeName::from(MEDIA_USAGE_TYPE);
    Ok(state
        .store
        .get_many(&usage, &sets)
        .await?
        .iter()
        .any(|set| {
            let Some(Value::String(key)) = set.get("holder") else {
                return false;
            };
            let Some((kind, holder)) = key.split_once(':') else {
                return false;
            };
            let type_name = match kind {
                "post" => POST_TYPE,
                "page" => PAGE_TYPE,
                _ => return false,
            };
            holder
                .parse()
                .is_ok_and(|holder| published(type_name, &ObjectId(holder)))
        }))
}

/// The rows a back-relation of media item `id` names.
async fn links_to(state: &AppState, id: u64, field: &str) -> Result<Vec<ObjectId>> {
    let edge = Edge {
        type_name: TypeName::from(MEDIA_TYPE),
        id: ObjectId(id),
        field: field.to_owned(),
    };
    let links = state.store.get_links(&edge).await?;
    Ok(links.into_iter().map(|(row, _)| row).collect())
}

/// Read a query for a WordPress ID. A value that is not a whole number above 0 names none,
/// so its parameter is ignored. A repeated parameter counts by its last value, as PHP reads
/// it.
fn parse(query: &str) -> Option<IdLink> {
    let mut values: [Option<Cow<'_, [u8]>>; 5] = Default::default();
    let mut rest: Vec<&str> = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name: Cow<'_, [u8]> = percent_decode_str(name).into();
        if let Some(i) = ID_PARAMS.iter().position(|p| p.as_bytes() == &*name) {
            values[i] = Some(percent_decode_str(value).into());
        }
        if !DROPPED.iter().any(|p| p.as_bytes() == &*name) {
            rest.push(pair);
        }
    }
    let (i, digits) = values
        .iter()
        .enumerate()
        .find_map(|(i, v)| Some((i, whole_number(v.as_deref()?)?)))?;
    Some(IdLink {
        kind: match ID_PARAMS[i] {
            "cat" => IdKind::Category,
            "author" => IdKind::Author,
            _ => IdKind::Item,
        },
        id: digits.parse().ok(),
        rest: rest.join("&"),
    })
}

/// `value` when it is a whole number above 0, in digits alone.
fn whole_number(value: &[u8]) -> Option<&str> {
    let digits = std::str::from_utf8(value).ok()?;
    (digits.bytes().all(|b| b.is_ascii_digit()) && digits.bytes().any(|b| b != b'0'))
        .then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(kind: IdKind, id: u64, rest: &str) -> Option<IdLink> {
        Some(IdLink {
            kind,
            id: Some(id),
            rest: rest.to_owned(),
        })
    }

    #[test]
    fn each_parameter_names_an_id() {
        assert_eq!(parse("p=1"), link(IdKind::Item, 1, ""));
        assert_eq!(parse("page_id=99"), link(IdKind::Item, 99, ""));
        assert_eq!(parse("attachment_id=20"), link(IdKind::Item, 20, ""));
        assert_eq!(parse("cat=3"), link(IdKind::Category, 3, ""));
        assert_eq!(parse("%70=%31"), link(IdKind::Item, 1, ""));
        assert_eq!(parse("p=007"), link(IdKind::Item, 7, ""));
        assert_eq!(parse("author=2"), link(IdKind::Author, 2, ""));
        assert_eq!(parse("cat=3&author=2"), link(IdKind::Category, 3, ""));
        assert_eq!(parse("author=2&p=1"), link(IdKind::Item, 1, ""));
    }

    #[test]
    fn other_parameters_carry_over_as_they_came() {
        assert_eq!(
            parse("utm_source=a%20b&p=1&&post_type=page&utm_medium=x&flag"),
            link(IdKind::Item, 1, "utm_source=a%20b&utm_medium=x&flag")
        );
        assert_eq!(parse("cat=3&p=1&x=1"), link(IdKind::Item, 1, "x=1"));
    }

    #[test]
    fn a_value_that_is_no_id_is_ignored() {
        for query in [
            "",
            "p",
            "p=",
            "p=0",
            "p=abc",
            "p=-1",
            "p=%2B1",
            "p=1.5",
            "p=1a",
            "cat=1,2",
            "p[]=1",
            "P=1",
            "p=%FF",
            "s=p&utm_source=p",
        ] {
            assert_eq!(parse(query), None, "{query}");
        }
        assert_eq!(parse("p=abc&cat=3"), link(IdKind::Category, 3, ""));
    }

    #[test]
    fn a_repeated_parameter_counts_by_its_last_value() {
        assert_eq!(parse("p=1&p=2"), link(IdKind::Item, 2, ""));
        assert_eq!(parse("p=1&p=x"), None);
    }

    #[test]
    fn a_number_too_large_is_an_id_nothing_has() {
        let huge = parse(&format!("p={}", "9".repeat(5000))).expect("an ID link");
        assert_eq!(huge.id, None);
    }
}
