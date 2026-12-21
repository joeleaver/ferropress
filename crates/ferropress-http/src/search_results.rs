//! The search results page: `/?s=words` (and `&paged=2`), the address WordPress answers
//! searches at, so a theme's search form, the Search widget and old search links all land
//! here (`docs/design/keyword-search.md`).
//!
//! Only a request for the site root whose query carries `s` is answered; every other request
//! goes on as if this module were not here. The search reads only the in-memory keyword index
//! ([`ferropress_serve::SearchIndexHandle`]), which holds published posts and pages alone, so
//! no draft, private or scheduled entry can be found. The store is read only for the listed
//! results' authors, terms and featured images, a fixed few batched reads a page
//! ([`ResultLinks::read`]), for a bounded number of pages at once.
//!
//! The page is rendered per request and never cached (`Cache-Control: no-store`), and asks
//! search engines not to index it (`X-Robots-Tag` here, `site.noindex` in the theme). A
//! page number past the last page is the site's 404. A server already ranking, or reading the
//! store for, as many searches as it will at once answers 503 with `Retry-After`.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

use ferropress_serve::search::{Query, SearchError};
use ferropress_serve::{
    ResultLinks, SEARCH_PAGE_PARAM, SEARCH_PARAM, SearchPage, search_page_count, status_page,
};

use crate::{AppState, error_pages};

/// The parameters of a results page request.
#[derive(Debug, PartialEq, Eq)]
struct Params {
    /// The words, as sent (the last `s`, as WordPress reads a parameter given twice).
    words: String,
    /// The page asked for, from 1; `None` for a value that is no page number.
    page: Option<usize>,
}

/// Read `s` and `paged` from a root request's `query`, or `None` when it has no `s`.
fn parse(query: &str) -> Option<Params> {
    let mut words = None;
    let mut paged = None;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if key == SEARCH_PARAM {
            words = Some(value.into_owned());
        } else if key == SEARCH_PAGE_PARAM {
            paged = Some(value.into_owned());
        }
    }
    let page = match paged.as_deref().map(str::trim) {
        None | Some("") => Some(1),
        Some(n) => n.parse::<usize>().ok().filter(|&n| n >= 1),
    };
    Some(Params {
        words: words?,
        page,
    })
}

/// Answer a request for the site root with `query`, or `None` when it is no search. Every
/// answer, its 404, 500 and 503 included, is marked never to be stored: a cache that leaves
/// the query out of its key would otherwise hand it to a visitor asking for the front page.
pub(crate) async fn respond(state: &AppState, query: &str, raw_path: &str) -> Option<Response> {
    let params = parse(query)?;
    Some(uncached(answer(state, params, raw_path).await))
}

/// The answer to a results page request.
async fn answer(state: &AppState, params: Params, raw_path: &str) -> Response {
    let Some(page) = params.page else {
        return error_pages::page_not_found(state, raw_path).await;
    };
    let query = Query::parse(&params.words);
    let ranked = match state.search_index.search(&query).await {
        Ok(ranked) => ranked,
        Err(SearchError::Busy) => return busy(state),
        Err(SearchError::Failed(cause)) => {
            tracing::error!(%cause, "keyword search failed");
            return error_pages::page_server_error(state);
        }
    };
    let snapshot = state.chrome();
    let chrome = snapshot.chrome();
    if page > search_page_count(chrome.settings, &ranked) {
        return error_pages::page_not_found(state, raw_path).await;
    }
    // The listed results' bylines, terms and images. A store that cannot answer costs the
    // page those, not the results the index already found. The reads take a turn, as the
    // ranking did: a flood of searches must not become a flood of store reads.
    let links = if ranked.hits.is_empty() {
        ResultLinks::none()
    } else {
        let Ok(_turn) = state.search_index.read_turn().await else {
            return busy(state);
        };
        match ResultLinks::read(&state.store, chrome.settings, &ranked, page).await {
            Ok(links) => links,
            Err(cause) => {
                tracing::error!(%cause, "reading the search results' authors and terms failed");
                ResultLinks::none()
            }
        }
    };
    let html = state
        .theme
        .serving()
        .render_search(
            &chrome,
            SearchPage {
                query: &query,
                ranked: &ranked,
                page,
                links: &links,
            },
        )
        .await;
    (StatusCode::OK, Html(html)).into_response()
}

/// The 503 for a server answering as many searches as it will at once.
fn busy(state: &AppState) -> Response {
    let html = status_page(
        state.settings.current().title_or_default(),
        "Search is busy",
        "Too many searches are running right now. Please try again in a moment.",
    );
    let mut response = (StatusCode::SERVICE_UNAVAILABLE, Html(html)).into_response();
    response.headers_mut().insert(
        header::RETRY_AFTER,
        HeaderValue::from(ferropress_serve::search::QUEUE_WAIT.as_secs()),
    );
    response
}

/// `response`, marked never to be stored and not to be indexed.
fn uncached(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(words: &str, page: Option<usize>) -> Option<Params> {
        Some(Params {
            words: words.to_owned(),
            page,
        })
    }

    #[test]
    fn the_words_and_page_are_read_as_a_form_sends_them() {
        assert_eq!(parse("s=red+roses"), params("red roses", Some(1)));
        assert_eq!(parse("s=caf%C3%A9&paged=3"), params("café", Some(3)));
        assert_eq!(parse("paged=2&s=x"), params("x", Some(2)));
        assert_eq!(parse("s="), params("", Some(1)));
        assert_eq!(parse("s=a&s=b"), params("b", Some(1)));
        assert_eq!(parse("s=a&paged=2&paged=3"), params("a", Some(3)));
        assert_eq!(parse("s=x&paged="), params("x", Some(1)));
    }

    #[test]
    fn a_bad_page_number_is_no_page() {
        for query in [
            "s=x&paged=0",
            "s=x&paged=-1",
            "s=x&paged=two",
            "s=x&paged=99999999999999999999999",
        ] {
            assert_eq!(parse(query), params("x", None), "{query}");
        }
    }

    #[test]
    fn a_query_without_s_is_no_search() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("p=42"), None);
        assert_eq!(parse("paged=2"), None);
        assert_eq!(parse("search=x"), None);
    }
}
