//! The keyword-search results page (`docs/design/keyword-search.md`, "The results page"):
//! what `/?s=<words>` shows.
//!
//! It renders through the active theme's OPTIONAL `search.html` ([`SEARCH_TEMPLATE`]) with the
//! shared chrome fields plus `title` and `search`. A theme without one, or whose `search.html`
//! fails at render time, gets [`search_fallback`], core's small self-contained page, as a
//! missing `404.html` gets the not-found fallback. The page is never cached and never
//! indexable; the caller (the HTTP layer) ranks the query, reads the listed results'
//! relations ([`ResultLinks::read`]) and picks the status.
//!
//! A result carries what a listing row (`posts[]`) carries where it applies to its kind: its
//! excerpt cut to the theme's `[listing] excerpt_chars`, byline, terms (a post's), featured
//! image and comment state, resolved live as a row's are. It does not carry a row's rendered
//! `body` or `lead`: a results page is rendered per request, never cached, and rendering every
//! listed entry's body there would cost a store read and a full render per result.

use super::*;
use crate::Chrome;
use crate::search::{EntryKind, Query, Ranked};

pub use super::search_links::ResultLinks;
use super::search_links::page_hits;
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
    /// The relations of this page's results ([`ResultLinks::read`]); a result missing from
    /// it shows without author, terms or featured image.
    pub links: &'a ResultLinks,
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

/// `search.results[]`: a listing row's fields ([`PostSummary`]) that apply to a result, and
/// its kind.
#[derive(Serialize)]
struct SearchResultCtx {
    title: String,
    url: String,
    excerpt: String,
    dateline: Option<String>,
    kind: &'static str,
    author: Option<String>,
    author_url: Option<String>,
    terms: Vec<TermChipCtx>,
    featured_image: Option<String>,
    featured_image_srcset: Option<String>,
    featured_image_width: Option<u32>,
    featured_image_height: Option<u32>,
    comments_open: bool,
    comment_count: u32,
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
    /// settings, bylines and chips resolved from the live directories, and derived excerpts
    /// cut to `excerpt_chars` (the theme's `[listing] excerpt_chars`).
    fn of(page: SearchPage<'_>, chrome: &Chrome<'_>, excerpt_chars: usize) -> Self {
        let settings = chrome.settings;
        let total_pages = search_page_count(settings, page.ranked);
        let typography = typography(settings);
        let no_links = super::search_links::EntryLinks::default();
        let results = page_hits(page.ranked, settings, page.page)
            .iter()
            .map(|hit| {
                let shown = &hit.shown;
                let links = page.links.of(hit.key).unwrap_or(&no_links);
                let featured = links.featured.as_ref();
                SearchResultCtx {
                    title: typography.text(&shown.title),
                    url: encode_path(hit.public_path(settings.front_page_id)),
                    // Cut first, then curled, as a listing row's.
                    excerpt: typography.text(&shown.excerpt(excerpt_chars)),
                    dateline: shown.published_at.map(|ms| {
                        datefmt::format_datetime(ms, &settings.date_format, &settings.timezone)
                    }),
                    kind: hit.key.kind.as_str(),
                    author: links
                        .author
                        .and_then(|id| chrome.authors.name(id))
                        .map(str::to_owned),
                    author_url: links.author.and_then(|id| chrome.author_url(id)),
                    terms: resolve_chips(chrome.taxonomies, &links.term_ids),
                    featured_image: featured.map(|f| f.url.clone()),
                    featured_image_srcset: featured.and_then(|f| f.srcset.clone()),
                    featured_image_width: featured.and_then(|f| f.width),
                    featured_image_height: featured.and_then(|f| f.height),
                    comments_open: settings.comments_open && shown.comments_open,
                    comment_count: chrome
                        .comment_counts
                        .of(hit.key.kind == EntryKind::Post, hit.key.id),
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
    let excerpt_chars = excerpt_chars_of(theme);
    match render_theme_search(theme, chrome, page).await {
        None => search_fallback(chrome, page, excerpt_chars),
        Some(Ok(html)) => html,
        Some(Err(e)) => {
            tracing::error!(error = %e, "theme search.html failed to render; serving the core fallback");
            search_fallback(chrome, page, excerpt_chars)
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
        search: SearchCtx::of(page, chrome, excerpt_chars_of(theme)),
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
    let snapshot = tests::chrome_with(settings);
    let links = ResultLinks::none();
    let mut search = SearchCtx::of(
        SearchPage {
            query: &query,
            ranked: &ranked,
            page: 2,
            links: &links,
        },
        &snapshot.chrome(),
        EXCERPT_CHARS_DEFAULT,
    );
    // The live directories resolve nothing here: fill what they would.
    let first = &mut search.results[0];
    first.author = Some("A. Writer".to_owned());
    first.author_url = Some("/author/a-writer".to_owned());
    first.terms = vec![TermChipCtx {
        name: "Garden".to_owned(),
        href: "/category/garden".to_owned(),
        taxonomy: "category".to_owned(),
        hierarchical: true,
    }];
    first.featured_image = Some("/media/x".to_owned());
    first.featured_image_srcset = Some("/media/x 800w".to_owned());
    first.featured_image_width = Some(800);
    first.featured_image_height = Some(600);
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
        search,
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
                    own_excerpt: String::new(),
                    summary_head: format!("Summary {id}"),
                    published_at: Some(1_700_000_000_000),
                    comments_open: true,
                },
            })
            .collect(),
    }
}

/// Core's results page, for a theme without a renderable `search.html`: the site title, the
/// heading, a search box holding the query, the results in order (each with its date and
/// byline, its derived excerpt cut to `excerpt_chars`) and a pager. Every text is escaped.
pub(crate) fn search_fallback(
    chrome: &Chrome<'_>,
    page: SearchPage<'_>,
    excerpt_chars: usize,
) -> String {
    let settings = chrome.settings;
    let ctx = SearchCtx::of(page, chrome, excerpt_chars);
    let site = escape_html(settings.title_or_default());
    let title = escape_html(&typography(settings).text(&search_title(page.query)));
    let query = escape_html(&ctx.query);
    let mut list = String::new();
    for r in &ctx.results {
        let byline = r
            .author
            .as_deref()
            .map(|name| format!("by {}", escape_html(name)));
        let meta: Vec<String> = r
            .dateline
            .as_deref()
            .map(escape_html)
            .into_iter()
            .chain(byline)
            .collect();
        let date = if meta.is_empty() {
            String::new()
        } else {
            format!(r#" <span class="date">{}</span>"#, meta.join(" · "))
        };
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

    /// A chrome snapshot with `settings` and nothing else: no authors, terms or comments.
    pub(super) fn chrome_with(settings: SiteSettings) -> ChromeSnapshot {
        ChromeSnapshot {
            settings: Arc::new(settings),
            authors: Arc::default(),
            menus: Arc::default(),
            index: Arc::default(),
            comment_counts: Arc::default(),
            taxonomies: Arc::default(),
            widgets: Arc::default(),
            features: Features::default(),
        }
    }

    /// `total` matches, of which the first `listed` are kept, as the index caps them.
    fn capped(total: usize, listed: u64) -> Ranked {
        Ranked {
            total,
            ..sample_ranked(listed)
        }
    }

    #[test]
    fn a_result_carries_its_links_resolved_live_and_its_excerpt_at_the_length_asked() {
        use super::super::search_links::EntryLinks;
        use crate::search::{EntryKey, EntryKind};
        let mut ranked = sample_ranked(2);
        ranked.hits[0].shown.summary_head = "word ".repeat(100);
        ranked.hits[1].shown.comments_open = false;
        let featured = FeaturedImage {
            url: "/media/a".to_owned(),
            width: Some(640),
            height: Some(480),
            srcset: None,
        };
        let links = ResultLinks::none().with(
            EntryKey {
                kind: EntryKind::Post,
                id: 1,
            },
            EntryLinks {
                author: Some(9),
                term_ids: vec![404],
                featured: Some(featured),
            },
        );
        let mut snapshot = chrome_with(SiteSettings::default());
        snapshot.authors = Arc::new(AuthorDirectory::from_pairs([(9, "Ada".to_owned())]));
        let query = Query::parse("word");
        let page = SearchPage {
            query: &query,
            ranked: &ranked,
            page: 1,
            links: &links,
        };
        let ctx = SearchCtx::of(page, &snapshot.chrome(), 40);
        let [post, page_hit] = &ctx.results[..] else {
            panic!("two results");
        };
        assert_eq!(post.author.as_deref(), Some("Ada"));
        // A term the live set does not hold is dropped, as on a listing row.
        assert!(post.terms.is_empty());
        assert_eq!(post.featured_image.as_deref(), Some("/media/a"));
        assert_eq!(post.featured_image_width, Some(640));
        assert!(post.excerpt.chars().count() <= 41, "{}", post.excerpt);
        assert!(post.excerpt.ends_with('…'));
        assert!(post.comments_open);
        // The page read no links: no byline, chips or image; closed on its own setting.
        assert_eq!(page_hit.author, None);
        assert!(page_hit.terms.is_empty());
        assert_eq!(page_hit.featured_image, None);
        assert!(!page_hit.comments_open);

        // Closed site-wide closes every result.
        let closed = SiteSettings {
            comments_open: false,
            ..SiteSettings::default()
        };
        let snapshot = chrome_with(closed);
        let ctx = SearchCtx::of(page, &snapshot.chrome(), 40);
        assert!(ctx.results.iter().all(|r| !r.comments_open));
    }

    #[test]
    fn a_page_of_results_is_its_slice_and_past_the_end_is_empty() {
        let ranked = sample_ranked(12);
        let settings = SiteSettings {
            posts_per_page: 5,
            ..SiteSettings::default()
        };
        let ids = |page| -> Vec<u64> {
            page_hits(&ranked, &settings, page)
                .iter()
                .map(|h| h.key.id)
                .collect()
        };
        assert_eq!(ids(1), [1, 2, 3, 4, 5]);
        assert_eq!(ids(3), [11, 12]);
        assert!(ids(4).is_empty());
        assert!(ids(usize::MAX).is_empty());
        assert_eq!(ids(0), ids(1));
    }

    #[test]
    fn the_fallback_says_when_fewer_are_listed_than_match() {
        let query = Query::parse("garden");
        let snapshot = chrome_with(SiteSettings::default());
        let chrome = snapshot.chrome();
        let links = ResultLinks::none();
        let page = |ranked| SearchPage {
            query: &query,
            ranked,
            page: 1,
            links: &links,
        };
        let many = capped(150, 100);
        let html = search_fallback(&chrome, page(&many), EXCERPT_CHARS_DEFAULT);
        assert!(
            html.contains("150 results; the best 100 are listed"),
            "{html}"
        );
        let few = capped(12, 12);
        let html = search_fallback(&chrome, page(&few), EXCERPT_CHARS_DEFAULT);
        assert!(html.contains("12 results"), "{html}");
        assert!(!html.contains("listed"), "{html}");
    }
}
