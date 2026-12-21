//! WordPress ID and date links on an imported site: `/?p=42`, `/?page_id=7`,
//! `/?attachment_id=20`, `/?cat=3` and `/?author=2` answer 301 to the current URL of what the
//! import made of that item, and `/?m=201601` to that month's archive (`docs/import.md`, *ID
//! links*). An author's is its archive, so an author without one (archives off, or no
//! published posts) is a 404, as is a period without an archive. With `feed=` the answer is a
//! 301 to a feed instead: the site's, or that of what the link names ([`feed`]).
//!
//! Only a request for the site root whose query names a WordPress ID, date or feed is looked
//! at, and only on a site that holds a WordPress import; every other request goes on as if
//! this module were not here. The lookup reads the in-memory tables the regen loop keeps
//! ([`ferropress_serve::ImportedLinks`], the content index, the taxonomy set), plus, for an
//! attachment, reads by id of the image and of what uses it, and for a period with posts, the
//! check that no post or page has its archive's address.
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
    MEDIA_TYPE, MEDIA_USAGE_TYPE, PAGE_TYPE, POST_TYPE, SITE_FILE_TYPE, encode_path,
    is_media_token, media_url,
};
use ferropress_serve::{
    ContentIndex, ImportedTarget, SEARCH_PARAM, author_archive_url, is_date_archive,
};

use crate::{AppState, error_pages};

mod feed;

use feed::Feed;

/// The parameters that name a WordPress ID or date, the one that decides first when a link
/// carries several: WordPress shows a single item before any archive, and its canonical
/// redirect follows a date before a category or an author.
const LINK_PARAMS: [&str; 6] = ["p", "page_id", "attachment_id", DATE_PARAM, "cat", "author"];
/// The parameter that names a year, month or day.
const DATE_PARAM: &str = "m";
/// The type WordPress writes beside an ID. Like [`LINK_PARAMS`] it is about the item rather
/// than the visit, so none of them is carried to the target.
const TYPE_PARAM: &str = "post_type";

/// What a query names. The three ID kinds are WordPress's ID sequences; an ID is `None` for a
/// number too large to be anyone's.
#[derive(Debug, PartialEq, Eq)]
enum Named {
    /// A post, page or attachment: they share one sequence.
    Item(Option<u64>),
    Category(Option<u64>),
    Author(Option<u64>),
    /// A period, as its archive's path without the leading slash (`2016/01`); `None` for
    /// digits that are not a year, month or day. Whether it is a real date with an archive is
    /// [`is_date_archive`]'s to say.
    Date(Option<String>),
}

/// What a WordPress link asks for.
#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    /// The page of what the query names.
    Page(Named),
    /// A feed: of what the query names, or the site's own when it names nothing.
    Feed(Feed, Option<Named>),
}

/// A query that names a WordPress ID, date or feed.
#[derive(Debug, PartialEq, Eq)]
struct Link {
    wanted: Wanted,
    /// The other parameters, as they came.
    rest: String,
}

/// Answer a request for the site root with `query`, or `None` when it is no ID,
/// date or feed link.
pub(crate) async fn respond(state: &AppState, query: &str) -> Option<Response> {
    let link = parse(query)?;
    if state.imported_links.is_empty() {
        return None;
    }
    let target = match &link.wanted {
        Wanted::Page(named) => target_url(state, named).await,
        Wanted::Feed(feed, named) => feed.target_url(state, named.as_ref()).await,
    };
    let mut response = match target {
        Ok(Some(to)) => {
            let to = with_query(to, &link.rest);
            (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, to)]).into_response()
        }
        Ok(None) => error_pages::page_not_found(state, "/").await,
        Err(e) => {
            tracing::error!(link = ?link.wanted, error = %e, "resolving a WordPress link failed");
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

/// `to` with the parameters `rest` added: after any it has, and before a fragment (a recorded
/// redirect's target can have both).
fn with_query(to: String, rest: &str) -> String {
    if rest.is_empty() {
        return to;
    }
    let (url, fragment) = to.split_at(to.find('#').unwrap_or(to.len()));
    let joint = if url.contains('?') { '&' } else { '?' };
    format!("{url}{joint}{rest}{fragment}")
}

/// The current public URL of what the link names, `None` when nothing it names is public.
async fn target_url(state: &AppState, named: &Named) -> Result<Option<String>> {
    let settings = state.settings.current();
    if let Named::Date(Some(period)) = named {
        let index = state.content_index.current();
        let live = is_date_archive(&state.store, &index, &settings, period).await?;
        return Ok(live.then(|| format!("/{period}")));
    }
    for target in candidates(state, named) {
        let index = state.content_index.current();
        let front = settings.front_page_id;
        let url = match target {
            ImportedTarget::Post(id) => index.canonical_href(POST_TYPE, id, front),
            ImportedTarget::Page(id) => index.canonical_href(PAGE_TYPE, id, front),
            ImportedTarget::Term(id) => state.taxonomies.current().archive_href(id),
            ImportedTarget::SiteFile(id) => site_file_path(state, id).await?,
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

/// What the imports made of the item, category or author a link names, the one to try first
/// first. Empty for a date, which no import records.
fn candidates(state: &AppState, named: &Named) -> Vec<ImportedTarget> {
    let site = &state.settings.current().url;
    match named {
        Named::Item(Some(id)) => state.imported_links.item(*id, site),
        Named::Category(Some(id)) => state.imported_links.category(*id, site),
        Named::Author(Some(id)) => state.imported_links.author(*id, site),
        Named::Item(None) | Named::Category(None) | Named::Author(None) | Named::Date(_) => {
            Vec::new()
        }
    }
}

/// The path of site file `id`, which anyone may ask for.
async fn site_file_path(state: &AppState, id: u64) -> Result<Option<String>> {
    match state
        .store
        .get(&TypeName::from(SITE_FILE_TYPE), ObjectId(id))
        .await
    {
        Ok(row) => Ok(match row.get("path") {
            Some(Value::String(path)) => Some(path.clone()),
            _ => None,
        }),
        Err(CoreError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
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

/// Read a query for a WordPress ID, date or feed. A value that names no ID or date (an ID that
/// is not a whole number above 0, a date without digits) leaves its parameter ignored. A repeated
/// parameter counts by its last value, as PHP reads it. In a search (`s`), a date narrows the
/// results in WordPress and never redirects, so it is left to the results page. A `feed` that
/// is no feed's name changes nothing, and is carried along like any other parameter.
fn parse(query: &str) -> Option<Link> {
    let mut values: [Option<Cow<'_, [u8]>>; LINK_PARAMS.len()] = Default::default();
    let mut rest: Vec<&str> = Vec::new();
    let mut search = false;
    let mut params = feed::Params::default();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name: Cow<'_, [u8]> = percent_decode_str(name).into();
        if let Some(i) = LINK_PARAMS.iter().position(|p| p.as_bytes() == &*name) {
            values[i] = Some(percent_decode_str(value).into());
        } else {
            params.read(&name, percent_decode_str(value).into());
            search |= SEARCH_PARAM.as_bytes() == &*name;
            if TYPE_PARAM.as_bytes() != &*name {
                rest.push(pair);
            }
        }
    }
    let named = LINK_PARAMS.iter().zip(&values).find_map(|(param, value)| {
        let value = value.as_deref()?;
        if *param == DATE_PARAM {
            return if search { None } else { date(value) };
        }
        let id = whole_number(value)?.parse().ok();
        Some(match *param {
            "cat" => Named::Category(id),
            "author" => Named::Author(id),
            _ => Named::Item(id),
        })
    });
    let wanted = match (params.feed(), named) {
        (Some(feed), named) => {
            // The site's own feed is not the one of a search, a tag or several categories.
            if named.is_none()
                && (search || params.narrowed || values.iter().flatten().any(|v| names_some(v)))
            {
                return None;
            }
            rest.retain(|pair| {
                let name = pair.split_once('=').map_or(*pair, |(name, _)| name);
                !feed::Params::owns(&Cow::from(percent_decode_str(name)))
            });
            Wanted::Feed(feed, named)
        }
        (None, named) => Wanted::Page(named?),
    };
    Some(Link {
        wanted,
        rest: rest.join("&"),
    })
}

/// The date `value` names, read as WordPress does: by its digits alone (`2016-01` is
/// `201601`), and none at all when there are none, or just a `0`.
fn date(value: &[u8]) -> Option<Named> {
    let digits: String = value
        .iter()
        .filter(|b| b.is_ascii_digit())
        .map(|&b| char::from(b))
        .collect();
    if digits.is_empty() || digits == "0" {
        return None;
    }
    Some(Named::Date(match digits.len() {
        4 => Some(digits),
        6 => Some(format!("{}/{}", &digits[..4], &digits[4..])),
        8 => Some(format!(
            "{}/{}/{}",
            &digits[..4],
            &digits[4..6],
            &digits[6..]
        )),
        _ => None,
    }))
}

/// Whether an ID parameter's value that is no single ID still picks something in WordPress:
/// `3,4` and `-3` do, while `abc` and `0` are as good as not there.
fn names_some(value: &[u8]) -> bool {
    value.iter().any(|b| matches!(b, b'1'..=b'9'))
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

    fn link(kind: fn(Option<u64>) -> Named, id: u64, rest: &str) -> Option<Link> {
        Some(Link {
            wanted: Wanted::Page(kind(Some(id))),
            rest: rest.to_owned(),
        })
    }

    fn date_link(path: &str, rest: &str) -> Option<Link> {
        Some(Link {
            wanted: Wanted::Page(Named::Date(Some(path.to_owned()))),
            rest: rest.to_owned(),
        })
    }

    #[test]
    fn each_parameter_names_an_id() {
        assert_eq!(parse("p=1"), link(Named::Item, 1, ""));
        assert_eq!(parse("page_id=99"), link(Named::Item, 99, ""));
        assert_eq!(parse("attachment_id=20"), link(Named::Item, 20, ""));
        assert_eq!(parse("cat=3"), link(Named::Category, 3, ""));
        assert_eq!(parse("%70=%31"), link(Named::Item, 1, ""));
        assert_eq!(parse("p=007"), link(Named::Item, 7, ""));
        assert_eq!(parse("author=2"), link(Named::Author, 2, ""));
        assert_eq!(parse("cat=3&author=2"), link(Named::Category, 3, ""));
        assert_eq!(parse("author=2&p=1"), link(Named::Item, 1, ""));
    }

    #[test]
    fn other_parameters_carry_over_as_they_came() {
        assert_eq!(
            parse("utm_source=a%20b&p=1&&post_type=page&utm_medium=x&flag"),
            link(Named::Item, 1, "utm_source=a%20b&utm_medium=x&flag")
        );
        assert_eq!(parse("cat=3&p=1&x=1"), link(Named::Item, 1, "x=1"));
    }

    #[test]
    fn parameters_join_the_ones_a_target_has() {
        for (to, rest, want) in [
            ("/a", "", "/a"),
            ("/a", "x=1", "/a?x=1"),
            ("/a?b=2", "x=1", "/a?b=2&x=1"),
            ("/a#top", "x=1", "/a?x=1#top"),
            ("/a?b=2#c?d", "x=1", "/a?b=2&x=1#c?d"),
        ] {
            assert_eq!(with_query(to.to_owned(), rest), want);
        }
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
        assert_eq!(parse("p=abc&cat=3"), link(Named::Category, 3, ""));
    }

    #[test]
    fn a_repeated_parameter_counts_by_its_last_value() {
        assert_eq!(parse("p=1&p=2"), link(Named::Item, 2, ""));
        assert_eq!(parse("p=1&p=x"), None);
    }

    #[test]
    fn a_number_too_large_is_an_id_nothing_has() {
        let huge = parse(&format!("p={}", "9".repeat(5000))).expect("an ID link");
        assert_eq!(huge.wanted, Wanted::Page(Named::Item(None)));
    }

    #[test]
    fn m_names_a_year_a_month_or_a_day() {
        assert_eq!(parse("m=2016"), date_link("2016", ""));
        assert_eq!(parse("m=201601&x=1"), date_link("2016/01", "x=1"));
        assert_eq!(parse("m=20160104"), date_link("2016/01/04", ""));
        assert_eq!(parse("m=2016&m=2017"), date_link("2017", ""));
        // By its digits alone, as WordPress reads it.
        assert_eq!(parse("m=2016-01"), date_link("2016/01", ""));
        // Digits that are no year, month or day: a date nothing has.
        for query in ["m=1", "m=201", "m=20161", "m=2016010", "m=2016010412"] {
            let link = parse(query).expect("a date link");
            assert_eq!(link.wanted, Wanted::Page(Named::Date(None)), "{query}");
        }
        for query in ["m", "m=", "m=0", "m=abc", "m[]=2016", "M=2016"] {
            assert_eq!(parse(query), None, "{query}");
        }
    }

    #[test]
    fn a_date_yields_to_an_item_and_a_search_but_not_to_an_archive() {
        for id in ["p", "page_id", "attachment_id"] {
            let query = format!("m=201601&{id}=1");
            assert_eq!(parse(&query), link(Named::Item, 1, ""), "{query}");
        }
        assert_eq!(parse("cat=3&author=2&m=2016"), date_link("2016", ""));
        assert_eq!(parse("m=2016&p=abc"), date_link("2016", ""));
        assert_eq!(parse("m=&cat=3"), link(Named::Category, 3, ""));
        assert_eq!(parse("s=x&m=2016"), None);
        assert_eq!(parse("m=2016&s=x&p=1"), link(Named::Item, 1, "s=x"));
    }
}
