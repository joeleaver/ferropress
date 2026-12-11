//! Step 7: render a sample of this site's own pages with the draft engine, uncached, and fail
//! on any render error, naming the page (`docs/design/theme-editing.md` section 4.2). The
//! sample is the front page and its page 2, the newest five posts, the newest three pages (one
//! with the Wide template if the site has one), the largest archive of a hierarchical
//! taxonomy (categories) and of a flat one (tags), and a 404.
//!
//! Every render goes through [`content::resolve_path`], the uncached read path, so the gate
//! reads the store and writes nothing: no cache entry, no row.
//!
//! A render the host fails (a stall, a full render queue) is retried a bounded number of
//! times; once one still fails, the rest of the sample is reported unchecked
//! (`server-busy`) rather than rendered (page 2 of the front page only if it exists).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use ferropress_core::error::CoreError;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{Object, PAGE_TYPE, POST_TYPE, TERM_TYPE};
use ferropress_theme::{ThemeEngine, ThemeError};

use super::report::{Issue, SampledPage};
use super::{GateSite, OUTPUT_WARN_BYTES, SERVER_BUSY, output_size_warning};
use crate::content::{
    self, Chrome, ResolveError, Resolved, is_published, sort_newest_first, str_field,
};
use crate::content_index::href_from_fields;
use crate::taxonomies::TaxonomySet;
use crate::templates::NOT_FOUND_TEMPLATE;
use crate::themes::host_retry::{is_host_failure, retry_async};
use crate::themes::load::engine_location;

/// The URL the 404 sample renders for: no real page lives under `/_fp/`.
pub(crate) const NOT_FOUND_SAMPLE_PATH: &str = "/_fp/theme-gate/no-such-page";

/// How many of the newest posts and pages the sample takes.
const NEWEST_POSTS: usize = 5;
const NEWEST_PAGES: usize = 3;

/// The `template` value of a page using the Wide template.
const WIDE_TEMPLATE_VALUE: &str = "page-wide";

/// Pick the sample, render each page with `engine`, and return the pages rendered with the
/// issues found (errors for render failures; output-size warnings go to step 8, in
/// `size_warnings`).
pub(crate) async fn render_sample(
    site: &GateSite,
    engine: &ThemeEngine,
    size_warnings: &mut Vec<Issue>,
) -> (Vec<SampledPage>, Vec<Issue>) {
    let chrome = site.chrome.chrome();
    let candidates = match pick_sample(&site.store, chrome.taxonomies).await {
        Ok(candidates) => candidates,
        Err(e) => {
            return (
                Vec::new(),
                vec![Issue::error(
                    "site-content",
                    format!("could not read the site's content to pick sample pages: {e}"),
                )],
            );
        }
    };
    let mut sampled = Vec::new();
    let mut issues = Vec::new();
    // The label of the first page whose render the host failed through every retry. The
    // host is failing renders then, so the pages after it are not rendered (each would spend
    // its own retries, minutes in all, inside a publish) but reported unchecked.
    let mut host_down: Option<String> = None;
    for page in candidates {
        if let Some(first) = &host_down {
            // Page 2 is a page of this site only when the galley spans pages: whether it is
            // needs no theme render, so it is reported unchecked exactly when it exists.
            match is_a_page(site, &chrome, &page).await {
                Ok(true) => {
                    issues.push(unchecked(&page, first));
                    sampled.push(page);
                }
                Ok(false) => {}
                Err(e) => {
                    issues.push(
                        Issue::error(
                            "site-content",
                            format!("{} ({}) could not be loaded: {e}", page.label, page.url),
                        )
                        .on_page(&page.url),
                    );
                    sampled.push(page);
                }
            }
            continue;
        }
        // A render the host fails (a stall, a full render queue) is tried again a bounded
        // number of times, as the loader's smoke renders are.
        let resolved = retry_async(
            || {
                content::resolve_path(
                    &site.store,
                    engine,
                    site.custom.as_ref(),
                    &chrome,
                    &page.url,
                )
            },
            |resolved| {
                matches!(resolved, Resolved::Error(ResolveError::Theme(e)) if is_host_failure(e))
            },
        )
        .await;
        match resolved {
            Resolved::Found(html) => {
                if html.len() > OUTPUT_WARN_BYTES {
                    size_warnings.push(
                        output_size_warning(html.len(), &format!("{} ({})", page.label, page.url))
                            .on_page(&page.url),
                    );
                }
                sampled.push(page);
            }
            // Page 2 of the front page exists only when the galley spans pages: not a page of
            // this site, so not part of the sample.
            Resolved::NotFound if page.url == FRONT_PAGE_2 => {}
            Resolved::NotFound => {
                // Not the theme's doing (content changed after the pick, or the URL doesn't
                // resolve); say why the page is missing from the sample.
                issues.push(
                    Issue::warning(
                        "page-gone",
                        format!(
                            "{} ({}) was picked for the sample but not found when rendered",
                            page.label, page.url
                        ),
                    )
                    .on_page(&page.url),
                );
            }
            Resolved::Error(ResolveError::Theme(e)) => {
                if is_host_failure(&e) {
                    host_down = Some(page.label.clone());
                }
                issues.push(theme_failure(&e, &page, None));
                sampled.push(page);
            }
            // The site's own content failed to load: not the theme's fault, but the page
            // went unchecked, so the gate can't pass it.
            Resolved::Error(ResolveError::Content(e)) => {
                issues.push(
                    Issue::error(
                        "site-content",
                        format!("{} ({}) could not be loaded: {e}", page.label, page.url),
                    )
                    .on_page(&page.url),
                );
                sampled.push(page);
            }
        }
    }
    let not_found = SampledPage {
        label: "a missing page (404)".to_owned(),
        url: NOT_FOUND_SAMPLE_PATH.to_owned(),
    };
    if let Some(first) = &host_down {
        if engine.has_template(NOT_FOUND_TEMPLATE) {
            issues.push(unchecked(&not_found, first));
            sampled.push(not_found);
        }
        return (sampled, issues);
    }
    let rendered = retry_async(
        || content::render_theme_not_found(engine, &chrome, NOT_FOUND_SAMPLE_PATH),
        |rendered| matches!(rendered, Some(Err(e)) if is_host_failure(e)),
    )
    .await;
    match rendered {
        // No 404.html: core's own page answers a miss, and the theme has nothing to render.
        None => {}
        Some(Ok(html)) => {
            if html.len() > OUTPUT_WARN_BYTES {
                size_warnings.push(
                    output_size_warning(html.len(), &not_found.label).on_page(&not_found.url),
                );
            }
            sampled.push(not_found);
        }
        Some(Err(e)) => {
            issues.push(theme_failure(&e, &not_found, Some("404.html")));
            sampled.push(not_found);
        }
    }
    (sampled, issues)
}

/// The front page's second page.
const FRONT_PAGE_2: &str = "/page/2";

/// Whether the sampled `page` is a page of this site, found without rendering it: every page
/// the sample picks is, except [`FRONT_PAGE_2`], which exists only when the front page is a
/// galley of more than one page.
async fn is_a_page(
    site: &GateSite,
    chrome: &Chrome<'_>,
    page: &SampledPage,
) -> Result<bool, CoreError> {
    if page.url != FRONT_PAGE_2 {
        return Ok(true);
    }
    content::build_front(&site.store, site.custom.as_ref(), chrome.settings, 2)
        .await
        .map(|front| front.is_some())
}

/// The issue for a sampled page the theme failed to render: a budget refusal is
/// `render-budget`, anything else `real-page`, at the template and line the engine blames
/// (else `fallback_template`, the template the page is known to use). A failure on the host's
/// account (for the gate, one that lasted through every retry) is [`SERVER_BUSY`], on the
/// page but in no file: the draft is not at fault, and the page went unchecked.
pub(crate) fn theme_failure(
    error: &ThemeError,
    page: &SampledPage,
    fallback_template: Option<&str>,
) -> Issue {
    if is_host_failure(error) {
        return Issue::error(
            SERVER_BUSY,
            format!(
                "{} ({}) could not be rendered to check it: the server failed the render, \
                 not the draft (try again): {error}",
                page.label, page.url
            ),
        )
        .on_page(&page.url);
    }
    let check = if error.is_budget() {
        "render-budget"
    } else {
        "real-page"
    };
    let issue = Issue::error(
        check,
        format!("{} ({}) failed to render: {error}", page.label, page.url),
    )
    .on_page(&page.url);
    let (path, line) = engine_location(error);
    match path.or_else(|| fallback_template.map(str::to_owned)) {
        Some(path) => issue.in_file(path, line),
        None => issue,
    }
}

/// The [`SERVER_BUSY`] issue for a sampled page not rendered because the host had already
/// failed the render of the page labelled `first` through every retry.
fn unchecked(page: &SampledPage, first: &str) -> Issue {
    Issue::error(
        SERVER_BUSY,
        format!(
            "{} ({}) was not rendered to check it: the server had just failed to render {first} \
             (not a fault of the draft; try again)",
            page.label, page.url
        ),
    )
    .on_page(&page.url)
}

/// The pages to render, in order, without duplicates.
async fn pick_sample(
    store: &Arc<dyn RhypeStore>,
    taxonomies: &TaxonomySet,
) -> Result<Vec<SampledPage>, CoreError> {
    let mut out = vec![
        sampled("front page", "/".to_owned()),
        sampled("front page, page 2", FRONT_PAGE_2.to_owned()),
    ];

    let mut posts: Vec<Object> = published(store, POST_TYPE).await?;
    sort_newest_first(&mut posts);
    let published_posts: HashSet<ObjectId> = posts.iter().map(|p| p.id).collect();
    for post in posts.iter().take(NEWEST_POSTS) {
        if let Some(url) = href(POST_TYPE, post) {
            out.push(sampled(
                &format!("post {:?}", str_field(post, "title")),
                url,
            ));
        }
    }

    let mut pages: Vec<Object> = published(store, PAGE_TYPE).await?;
    sort_newest_first(&mut pages);
    for page in newest_pages(&pages) {
        if let Some(url) = href(PAGE_TYPE, page) {
            let label = if is_wide(page) {
                format!("page {:?} (Wide template)", str_field(page, "title"))
            } else {
                format!("page {:?}", str_field(page, "title"))
            };
            out.push(sampled(&label, url));
        }
    }

    for (hierarchical, label) in [
        (true, "largest category archive"),
        (false, "largest tag archive"),
    ] {
        if let Some(term) = largest_term(store, taxonomies, &published_posts, hierarchical).await?
            && let Some(url) = taxonomies.archive_href(term)
        {
            let name = taxonomies.term(term).map_or("", |t| t.name.as_str());
            out.push(sampled(&format!("{label} {name:?}"), url));
        }
    }

    let mut seen = BTreeSet::new();
    out.retain(|page| seen.insert(page.url.clone()));
    Ok(out)
}

fn sampled(label: &str, url: String) -> SampledPage {
    SampledPage {
        label: label.to_owned(),
        url,
    }
}

/// Every published object of `type_name`.
async fn published(store: &Arc<dyn RhypeStore>, type_name: &str) -> Result<Vec<Object>, CoreError> {
    Ok(store
        .scan(&TypeName::from(type_name))
        .await?
        .into_iter()
        .filter(is_published)
        .collect())
}

/// The public URL of a post or page, as the content index derives it.
fn href(type_name: &str, obj: &Object) -> Option<String> {
    href_from_fields(type_name, |field| match obj.get(field) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    })
}

fn is_wide(page: &Object) -> bool {
    matches!(page.get("template"), Some(Value::String(t)) if t == WIDE_TEMPLATE_VALUE)
}

/// The newest [`NEWEST_PAGES`] of `pages` (newest first), with the last swapped for the newest
/// Wide page when none of them uses the Wide template and an older page does.
fn newest_pages(pages: &[Object]) -> Vec<&Object> {
    let mut chosen: Vec<&Object> = pages.iter().take(NEWEST_PAGES).collect();
    if !chosen.iter().any(|p| is_wide(p))
        && let Some(wide) = pages.iter().skip(NEWEST_PAGES).find(|p| is_wide(p))
    {
        chosen.pop();
        chosen.push(wide);
    }
    chosen
}

/// The term, of a hierarchical taxonomy (`hierarchical`) or a flat one, whose archive lists
/// the most published posts (its own and its descendants', as the archive does); ties go to
/// the lower id. `None` when no such taxonomy has a term.
async fn largest_term(
    store: &Arc<dyn RhypeStore>,
    taxonomies: &TaxonomySet,
    published_posts: &HashSet<ObjectId>,
    hierarchical: bool,
) -> Result<Option<u64>, CoreError> {
    let terms: Vec<u64> = taxonomies
        .taxonomy_keys()
        .filter(|key| {
            taxonomies
                .taxonomy(key)
                .is_some_and(|t| t.hierarchical == hierarchical)
        })
        .flat_map(|key| taxonomies.terms_of(key).iter().copied())
        .collect();
    if terms.is_empty() {
        return Ok(None);
    }
    let ids: Vec<ObjectId> = terms.iter().map(|&id| ObjectId(id)).collect();
    let members = store
        .get_links_many(&TypeName::from(TERM_TYPE), &ids, "objects")
        .await?;
    let direct: std::collections::HashMap<u64, &Vec<ObjectId>> =
        terms.iter().copied().zip(members.iter()).collect();
    let count = |term: u64| -> usize {
        let mut rollup = taxonomies.descendants(term);
        rollup.push(term);
        rollup
            .iter()
            .filter_map(|t| direct.get(t))
            .flat_map(|links| links.iter())
            .filter(|id| published_posts.contains(id))
            .collect::<HashSet<_>>()
            .len()
    };
    Ok(terms
        .iter()
        .map(|&term| (count(term), std::cmp::Reverse(term)))
        .max()
        .map(|(_, std::cmp::Reverse(term))| term))
}
