//! The keyword-search results page (`docs/design/keyword-search.md`, "The results page"):
//! what `/?s=<words>` shows.
//!
//! It renders through the active theme's OPTIONAL `search.html` ([`SEARCH_TEMPLATE`]) with the
//! shared chrome fields plus `title` and `search`. A theme without one, or whose `search.html`
//! fails at render time, gets [`search_fallback`], core's small self-contained page, as a
//! missing `404.html` gets the not-found fallback. The page is never cached and never
//! indexable; the caller (the HTTP layer) ranks the query and picks the status.

use super::*;
use crate::Chrome;
use crate::search::{Query, Ranked};
use crate::templates::SEARCH_TEMPLATE;

/// The query parameter the results page reads the words from (WordPress's).
pub const SEARCH_PARAM: &str = "s";
/// The query parameter for a later page of results (WordPress's).
pub const SEARCH_PAGE_PARAM: &str = "paged";
/// The most results one page lists, whatever `reading.posts_per_page` says.
const MAX_PER_PAGE: usize = 50;

/// One page of a query's results, to render.
#[derive(Debug, Clone, Copy)]
pub struct SearchPage<'a> {
    pub query: &'a Query,
    pub ranked: &'a Ranked,
    /// The page number, from 1. Must be in range ([`search_page_count`]).
    pub page: usize,
}

/// How many results a page of search results lists: the site's `posts_per_page`, at least 1
/// and at most [`MAX_PER_PAGE`].
pub fn search_per_page(settings: &SiteSettings) -> usize {
    usize::try_from(settings.posts_per_page)
        .unwrap_or(MAX_PER_PAGE)
        .clamp(1, MAX_PER_PAGE)
}

/// How many pages `ranked`'s listed results fill: at least 1 (no results is one page).
pub fn search_page_count(settings: &SiteSettings, ranked: &Ranked) -> usize {
    ranked.hits.len().div_ceil(search_per_page(settings)).max(1)
}

/// The address of page `page` of the results for `query`: `/?s=…`, with `&paged=N` past
/// the first. The words are percent-encoded as a query component (a space as `+`).
pub fn search_href(query: &str, page: usize) -> String {
    let words: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    if page > 1 {
        format!("/?{SEARCH_PARAM}={words}&{SEARCH_PAGE_PARAM}={page}")
    } else {
        format!("/?{SEARCH_PARAM}={words}")
    }
}

/// `search` in the template context.
#[derive(Serialize)]
pub(super) struct SearchCtx {
    query: String,
    total: usize,
    /// How many of the `total` the pages list: the best [`crate::search::MAX_RESULTS`].
    listed: usize,
    results: Vec<SearchResultCtx>,
    pager: Option<SearchPagerCtx>,
}

/// `search.results[]`.
#[derive(Serialize)]
struct SearchResultCtx {
    title: String,
    url: String,
    excerpt: String,
    dateline: Option<String>,
    kind: &'static str,
}

/// `search.pager`: the listing pager's fields, so a theme can reuse its markup.
#[derive(Serialize)]
struct SearchPagerCtx {
    older: Option<String>,
    newer: Option<String>,
    page: usize,
    total_pages: usize,
}

impl SearchCtx {
    /// `page` as a template reads it, its titles, excerpts and dates shown per the live
    /// settings.
    fn of(page: SearchPage<'_>, settings: &SiteSettings) -> Self {
        let per_page = search_per_page(settings);
        let total_pages = search_page_count(settings, page.ranked);
        let typography = typography(settings);
        let results = page
            .ranked
            .hits
            .iter()
            .skip((page.page.max(1) - 1) * per_page)
            .take(per_page)
            .map(|hit| {
                let shown = &hit.shown;
                SearchResultCtx {
                    title: typography.text(&shown.title),
                    url: encode_path(hit.public_path(settings.front_page_id)),
                    excerpt: typography.text(&shown.summary),
                    dateline: shown.published_at.map(|ms| {
                        datefmt::format_datetime(ms, &settings.date_format, &settings.timezone)
                    }),
                    kind: hit.key.kind.as_str(),
                }
            })
            .collect();
        let text = &page.query.text;
        let pager = (total_pages > 1).then(|| SearchPagerCtx {
            older: (page.page < total_pages).then(|| search_href(text, page.page + 1)),
            newer: (page.page > 1).then(|| search_href(text, page.page - 1)),
            page: page.page,
            total_pages,
        });
        SearchCtx {
            query: text.clone(),
            total: page.ranked.total,
            listed: page.ranked.hits.len(),
            results,
            pager,
        }
    }
}

/// The page's heading: `Search results for “words”`, or `Search` with no words.
pub fn search_title(query: &Query) -> String {
    if query.text.is_empty() {
        "Search".to_owned()
    } else {
        format!("Search results for \u{201c}{}\u{201d}", query.text)
    }
}

/// The context `search.html` is rendered with: the shared chrome fields, `title`, `search`.
#[derive(Serialize)]
struct SearchPageCtx<'a> {
    page_title: String,
    page_description: Option<&'a str>,
    canonical: Option<&'a str>,
    site: SiteCtx<'a>,
    is_home: bool,
    preview_status: Option<&'a str>,
    nav: BTreeMap<String, Vec<MenuItemCtx>>,
    features: Features,
    widgets: &'a BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
    title: String,
    search: SearchCtx,
}

/// Render `page` with the active theme, falling back to core's [`search_fallback`] when the
/// theme has no `search.html` or its render fails (logged). Infallible: there is always a
/// page to send.
pub async fn render_search(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    page: SearchPage<'_>,
) -> String {
    match render_theme_search(theme, chrome, page).await {
        None => search_fallback(chrome.settings, page),
        Some(Ok(html)) => html,
        Some(Err(e)) => {
            tracing::error!(error = %e, "theme search.html failed to render; serving the core fallback");
            search_fallback(chrome.settings, page)
        }
    }
}

/// The theme's own results page: `None` when the theme ships no `search.html`, otherwise its
/// render, error included.
pub(crate) async fn render_theme_search(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    page: SearchPage<'_>,
) -> Option<Result<String, ThemeError>> {
    if !theme.has_template(SEARCH_TEMPLATE) {
        return None;
    }
    let mut site = SiteCtx::from(chrome.settings);
    // One visitor's query: never a page to index.
    site.noindex = true;
    let title = typography(chrome.settings).text(&search_title(page.query));
    let ctx = SearchPageCtx {
        page_title: page_title(&title, chrome.settings),
        page_description: None,
        canonical: None,
        site,
        is_home: false,
        preview_status: None,
        nav: chrome.menus.compose(chrome.index, chrome.taxonomies, None),
        features: chrome.features,
        widgets: chrome.widget_areas(),
        title,
        search: SearchCtx::of(page, chrome.settings),
    };
    Some(theme.render_async(SEARCH_TEMPLATE, &ctx).await)
}

/// A fully populated results-page context, serialized, for the context reference check
/// (`context_doc`): every field set, so every key path shows.
#[cfg(test)]
pub(super) fn doc_probe(
    site: SiteCtx<'_>,
    nav: BTreeMap<String, Vec<MenuItemCtx>>,
    widgets: &BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
) -> serde_json::Value {
    let query = Query::parse("garden");
    let ranked = sample_ranked(12);
    let settings = SiteSettings {
        posts_per_page: 5,
        ..SiteSettings::default()
    };
    serde_json::to_value(SearchPageCtx {
        page_title: "Search results — Site".to_owned(),
        page_description: Some("d"),
        canonical: Some("/x"),
        site,
        is_home: false,
        preview_status: Some("Draft"),
        nav,
        features: Features {
            search: true,
            semantic_search: true,
        },
        widgets,
        title: search_title(&query),
        search: SearchCtx::of(
            SearchPage {
                query: &query,
                ranked: &ranked,
                page: 2,
            },
            &settings,
        ),
    })
    .expect("serializes")
}

/// `n` made-up results, every field set, alternating posts and pages.
#[cfg(test)]
fn sample_ranked(n: u64) -> Ranked {
    use crate::search::{EntryKey, EntryKind, EntryShown, Hit};
    Ranked {
        total: usize::try_from(n).expect("small"),
        hits: (1..=n)
            .map(|id| Hit {
                key: EntryKey {
                    kind: if id % 2 == 0 {
                        EntryKind::Page
                    } else {
                        EntryKind::Post
                    },
                    id,
                },
                shown: EntryShown {
                    title: format!("Result {id}"),
                    path: format!("/result-{id}"),
                    summary: format!("Summary {id}"),
                    published_at: Some(1_700_000_000_000),
                },
            })
            .collect(),
    }
}

/// Core's results page, for a theme without a renderable `search.html`: the site title, the
/// heading, a search box holding the query, the results in order and a pager. Every text is
/// escaped.
pub(crate) fn search_fallback(settings: &SiteSettings, page: SearchPage<'_>) -> String {
    let ctx = SearchCtx::of(page, settings);
    let site = escape_html(settings.title_or_default());
    let title = escape_html(&typography(settings).text(&search_title(page.query)));
    let query = escape_html(&ctx.query);
    let mut list = String::new();
    for r in &ctx.results {
        let date = r
            .dateline
            .as_deref()
            .map(|d| format!(r#" <span class="date">{}</span>"#, escape_html(d)))
            .unwrap_or_default();
        let excerpt = if r.excerpt.is_empty() {
            String::new()
        } else {
            format!("<p>{}</p>", escape_html(&r.excerpt))
        };
        list.push_str(&format!(
            r#"<li><a href="{}">{}</a>{date}{excerpt}</li>"#,
            escape_html(&r.url),
            escape_html(title_or_placeholder(&r.title)),
        ));
    }
    let summary = match (ctx.query.is_empty(), ctx.total) {
        (true, _) => "Type a word or two to search the site.".to_owned(),
        (false, 0) => "Nothing matched. Try different or fewer words.".to_owned(),
        (false, 1) => "1 result".to_owned(),
        (false, n) if ctx.listed < n => format!("{n} results; the best {} are listed", ctx.listed),
        (false, n) => format!("{n} results"),
    };
    let pager = match &ctx.pager {
        None => String::new(),
        Some(p) => {
            let newer = p
                .newer
                .as_deref()
                .map(|h| format!(r#"<a href="{}">&larr; Previous</a> "#, escape_html(h)))
                .unwrap_or_default();
            let older = p
                .older
                .as_deref()
                .map(|h| format!(r#" <a href="{}">Next &rarr;</a>"#, escape_html(h)))
                .unwrap_or_default();
            format!(
                r#"<nav class="pager">{newer}Page {} of {}{older}</nav>"#,
                p.page, p.total_pages
            )
        }
    };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>{title} — {site}</title>
<style>
  body {{ margin: 0; background: #EEEFEA; color: #383B40; font: 16px/1.5 system-ui, sans-serif; }}
  main {{ width: min(40rem, 100%); box-sizing: border-box; margin: 0 auto; padding: 3rem 1.5rem; }}
  .site {{ margin: 0 0 1.5rem; font-size: .8rem; letter-spacing: .2em; text-transform: uppercase; color: #6B6F76; }}
  .site a {{ color: inherit; text-decoration: none; }}
  h1 {{ margin: 0 0 1rem; font: 700 2rem/1.15 Georgia, serif; color: #17191C; }}
  a {{ color: #9A2E11; }}
  form {{ display: flex; gap: .5rem; margin: 0 0 1.5rem; }}
  input {{ flex: 1; font: inherit; padding: .5rem; border: 1px solid #B9BCB4; border-radius: 4px; }}
  button {{ font: inherit; padding: .5rem 1.25rem; border: 0; border-radius: 4px; background: #9A2E11; color: #fff; }}
  ol {{ padding: 0; list-style: none; }}
  li {{ margin: 0 0 1.25rem; }}
  li > a {{ font-weight: 600; }}
  li p {{ margin: .25rem 0 0; }}
  .date, .count {{ color: #6B6F76; font-size: .875rem; }}
</style>
</head>
<body>
<main>
<p class="site"><a href="/">{site}</a></p>
<h1>{title}</h1>
<form role="search" action="/" method="get"><input type="search" name="s" value="{query}" aria-label="Search"><button type="submit">Search</button></form>
<p class="count">{summary}</p>
<ol>{list}</ol>
{pager}
</main>
</body>
</html>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `total` matches, of which the first `listed` are kept, as the index caps them.
    fn capped(total: usize, listed: u64) -> Ranked {
        Ranked {
            total,
            ..sample_ranked(listed)
        }
    }

    #[test]
    fn the_fallback_says_when_fewer_are_listed_than_match() {
        let query = Query::parse("garden");
        let settings = SiteSettings::default();
        let page = |ranked| SearchPage {
            query: &query,
            ranked,
            page: 1,
        };
        let many = capped(150, 100);
        let html = search_fallback(&settings, page(&many));
        assert!(
            html.contains("150 results; the best 100 are listed"),
            "{html}"
        );
        let few = capped(12, 12);
        let html = search_fallback(&settings, page(&few));
        assert!(html.contains("12 results"), "{html}");
        assert!(!html.contains("listed"), "{html}");
    }
}
