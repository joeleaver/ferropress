//! The per-kind widget renderers: stored `config` + loaded [`Sources`] → the widget's BODY
//! HTML. The theme supplies each widget's wrapper and title; these supply what goes inside.
//!
//! Every body's root element carries `data-fp-widget="<kind>"`, a stable hook a theme's
//! script or stylesheet can target whatever wrapper the theme chose. Every author- or
//! visitor-supplied string is HTML-escaped here, and every author-supplied URL passes the
//! shared [`sanitize_href`] allow-list. The one kind that emits author markup, Custom HTML,
//! emits only what [`sanitize_widget_html`] kept (the board re-sanitizes on load, so a row
//! written under an older policy is cleaned before it is ever served).
//!
//! `None` means "nothing to show": the widget is left out of its area rather than rendered
//! as an empty box (an image whose media was deleted, a menu that no longer exists, a list
//! with no entries yet).

use std::collections::{BTreeMap, HashMap, HashSet};

use ferropress_core::{encode_path, sanitize_href, sanitize_widget_html};
use serde_json::{Map, Value as JsonValue};

use super::sources::{MAX_LIST_ITEMS, Sources};
use crate::content::{DatePeriod, escape_html, title_or_placeholder};
use crate::content_index::ContentEntry;
use crate::datefmt;
use crate::menus::{MenuItemCtx, compose_forest};
use crate::taxonomies::TermEntry;

/// A site path (a post's, page's or term archive's href, in the decoded form paths are
/// stored and compared in) as an `href` attribute value: percent-encoded once
/// ([`encode_path`]), then HTML-escaped.
fn site_href(path: &str) -> String {
    escape_html(&encode_path(path))
}

/// One stored widget config (the `Widget.config` JSON object).
pub(crate) type WidgetConfig = Map<String, JsonValue>;

/// A kind's renderer. See the module doc for the `None` rule.
pub(crate) type RenderFn = fn(&WidgetConfig, &Sources) -> Option<String>;

/// The taxonomy keys the default site seeds (`ferropress_core::seed`): the Categories
/// widget lists `category`, the Tag Cloud lists `tag`.
const CATEGORY_TAXONOMY: &str = "category";
const TAG_TAXONOMY: &str = "tag";

/// Tag Cloud font sizes (em) for the least- and most-used tag shown.
const CLOUD_MIN_EM: f64 = 0.8;
const CLOUD_MAX_EM: f64 = 1.8;

fn cfg_str<'a>(config: &'a WidgetConfig, key: &str) -> &'a str {
    config.get(key).and_then(JsonValue::as_str).unwrap_or("")
}

fn cfg_bool(config: &WidgetConfig, key: &str) -> bool {
    config
        .get(key)
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
}

/// A whole-number config value clamped to `min..=max`; `default` when absent or not a
/// number. The write path already validates against the schema's bounds; the clamp keeps
/// a row from an older schema (or hand-edited data) from ever asking for a huge list.
fn cfg_count(config: &WidgetConfig, key: &str, default: usize, min: usize, max: usize) -> usize {
    config
        .get(key)
        .and_then(JsonValue::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n.round().clamp(min as f64, max as f64) as usize)
        .unwrap_or(default)
}

fn cfg_id(config: &WidgetConfig, key: &str) -> Option<u64> {
    config.get(key).and_then(JsonValue::as_u64)
}

/// Escape-then-wrap: blank-line-separated paragraphs, single newlines as `<br>`. Never
/// interprets markup (the sanitizer's module doc pins this for the Text kind).
fn paragraphs(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    let mut out = String::new();
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut String| {
        if !para.is_empty() {
            let lines: Vec<String> = para.iter().map(|l| escape_html(l)).collect();
            out.push_str(&format!("<p>{}</p>", lines.join("<br>")));
            para.clear();
        }
    };
    for line in normalized.split('\n') {
        if line.trim().is_empty() {
            flush(&mut para, &mut out);
        } else {
            para.push(line.trim_end());
        }
    }
    flush(&mut para, &mut out);
    out
}

fn wrap(tag: &str, kind: &str, class: &str, inner: &str) -> String {
    format!(r#"<{tag} class="{class}" data-fp-widget="{kind}">{inner}</{tag}>"#)
}

pub(crate) fn text(config: &WidgetConfig, _: &Sources) -> Option<String> {
    let body = paragraphs(cfg_str(config, "content"));
    (!body.is_empty()).then(|| wrap("div", "text", "fp-widget-text", &body))
}

pub(crate) fn custom_html(config: &WidgetConfig, _: &Sources) -> Option<String> {
    // Sanitized at board load as well as on write; sanitizing again here costs one parse
    // per board build (never per request) and makes this function safe on its own.
    let html = sanitize_widget_html(cfg_str(config, "html"));
    (!html.trim().is_empty()).then(|| wrap("div", "custom_html", "fp-widget-html", &html))
}

/// The sign-up form, rendered visibly DISABLED: no newsletter provider exists yet, so
/// nothing may look as if it accepts an address (the registry's deferral rule). There is
/// no `action`, every control is `disabled`, and a status line says why.
pub(crate) fn newsletter(config: &WidgetConfig, _: &Sources) -> Option<String> {
    let mut inner = String::new();
    let headline = cfg_str(config, "headline").trim();
    if !headline.is_empty() {
        inner.push_str(&format!(
            r#"<p class="fp-newsletter__headline">{}</p>"#,
            escape_html(headline)
        ));
    }
    let blurb = cfg_str(config, "blurb");
    if !blurb.trim().is_empty() {
        inner.push_str(&format!(
            r#"<div class="fp-newsletter__blurb">{}</div>"#,
            paragraphs(blurb)
        ));
    }
    let button = match cfg_str(config, "button_label").trim() {
        "" => "Subscribe",
        label => label,
    };
    inner.push_str(&format!(
        concat!(
            r#"<form class="fp-newsletter__form" aria-disabled="true" onsubmit="return false">"#,
            r#"<label class="fp-newsletter__label">Email address "#,
            r#"<input type="email" name="email" autocomplete="email" disabled></label>"#,
            r#"<button type="submit" disabled>{}</button></form>"#,
            r#"<p class="fp-newsletter__status" role="status">Sign-ups are not open yet.</p>"#,
        ),
        escape_html(button)
    ));
    let privacy = cfg_str(config, "privacy_line").trim();
    if !privacy.is_empty() {
        inner.push_str(&format!(
            r#"<p class="fp-newsletter__privacy">{}</p>"#,
            escape_html(privacy)
        ));
    }
    Some(wrap("div", "newsletter", "fp-newsletter", &inner))
}

pub(crate) fn recent_posts(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let count = cfg_count(config, "count", 5, 1, MAX_LIST_ITEMS);
    let show_date = cfg_bool(config, "show_date");
    let items: String = sources
        .recent_posts
        .iter()
        .take(count)
        .map(|post| {
            let date = match (show_date, post.published_at) {
                (true, Some(ms)) => format!(
                    r#" <time datetime="{}">{}</time>"#,
                    escape_html(&datefmt::format_millis_utc(ms, "c")),
                    escape_html(&datefmt::format_datetime(
                        ms,
                        &sources.settings.date_format,
                        &sources.settings.timezone,
                    )),
                ),
                _ => String::new(),
            };
            format!(
                r#"<li><a href="{}">{}</a>{date}</li>"#,
                site_href(&post.href),
                escape_html(title_or_placeholder(&post.title))
            )
        })
        .collect();
    (!items.is_empty()).then(|| wrap("ul", "recent_posts", "fp-widget-list", &items))
}

pub(crate) fn recent_comments(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let count = cfg_count(config, "count", 5, 1, MAX_LIST_ITEMS);
    let items: String = sources
        .comments
        .iter()
        .take(count)
        .map(|c| {
            format!(
                r##"<li><span class="fp-widget-comment__author">{}</span> on <a href="{}#fp-comments">{}</a></li>"##,
                escape_html(&c.author),
                site_href(&c.target_href),
                escape_html(title_or_placeholder(&c.target_title))
            )
        })
        .collect();
    (!items.is_empty()).then(|| wrap("ul", "recent_comments", "fp-widget-list", &items))
}

/// Every month whose archive lists a published post, newest first. Months are the site
/// timezone's, as the archives' are ([`datefmt::local_date`]). A month is left out when its
/// address is not its archive: a published page at `2024/03` wins over the archive there.
/// With date archives off (`reading.date_archives`) there is nothing to link to, so nothing
/// shows.
pub(crate) fn archives(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let settings = &sources.settings;
    if !settings.date_archives {
        return None;
    }
    let show_counts = cfg_bool(config, "show_counts");
    let mut months: BTreeMap<(i32, Option<u8>), (DatePeriod, usize)> = BTreeMap::new();
    for at in sources.index.post_publish_dates() {
        if let Some(month) = DatePeriod::month_of(datefmt::local_date(at, &settings.timezone)) {
            let (_, count) = months
                .entry((month.year, month.month))
                .or_insert((month, 0));
            *count += 1;
        }
    }
    let pages: HashSet<&str> = sources.index.pages().map(|p| p.href.as_str()).collect();
    let items: String = months
        .values()
        .rev()
        .map(|(month, count)| (format!("/{}", month.path()), month, *count))
        .filter(|(href, ..)| !pages.contains(href.as_str()))
        .map(|(href, month, count)| {
            format!(
                r#"<li><a href="{}">{}</a>{}</li>"#,
                site_href(&href),
                escape_html(&month.display_name(settings)),
                count_suffix(show_counts, count)
            )
        })
        .collect();
    (!items.is_empty()).then(|| wrap("ul", "archives", "fp-widget-list", &items))
}

/// The published-post count after a list item's link, when the widget shows counts.
fn count_suffix(show: bool, count: usize) -> String {
    if show {
        format!(r#" <span class="fp-widget-count">({count})</span>"#)
    } else {
        String::new()
    }
}

/// Every category with at least one published post, in the taxonomy's pinned name order.
/// Empty categories are hidden (WordPress's default), so a link never leads to an empty
/// archive. With `top_level_only` (WordPress's "Show only top level categories") only root
/// categories are listed, each shown and counted by what its archive lists: its own posts and
/// its subcategories', each post once. So a parent whose posts are all filed under its
/// subcategories still appears.
pub(crate) fn categories(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let show_counts = cfg_bool(config, "show_counts");
    let links: Vec<(&str, String, usize)> = if cfg_bool(config, "top_level_only") {
        term_links_where(
            sources,
            CATEGORY_TAXONOMY,
            &sources.term_rollup_counts,
            |entry| entry.parent.is_none(),
        )
        .collect()
    } else {
        term_links(sources, CATEGORY_TAXONOMY).collect()
    };
    let items: String = links
        .into_iter()
        .map(|(name, href, count)| {
            format!(
                r#"<li><a href="{}">{}</a>{}</li>"#,
                site_href(&href),
                escape_html(name),
                count_suffix(show_counts, count)
            )
        })
        .collect();
    (!items.is_empty()).then(|| wrap("ul", "categories", "fp-widget-list", &items))
}

/// The `max_tags` most-used tags, shown alphabetically, each sized by its use count between
/// [`CLOUD_MIN_EM`] and [`CLOUD_MAX_EM`]; when every tag has the same count, all are the smallest.
pub(crate) fn tag_cloud(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let max_tags = cfg_count(config, "max_tags", 45, 5, 100);
    let mut tags: Vec<(&str, String, usize)> = term_links(sources, TAG_TAXONOMY).collect();
    // Most-used first (stable, so equal counts keep name order), keep the top N, then
    // display alphabetically.
    tags.sort_by_key(|t| std::cmp::Reverse(t.2));
    tags.truncate(max_tags);
    tags.sort_by_key(|t| t.0.to_lowercase());
    let (lo, hi) = tags
        .iter()
        .fold((usize::MAX, 0), |(lo, hi), t| (lo.min(t.2), hi.max(t.2)));
    let items: String = tags
        .iter()
        .map(|(name, href, count)| {
            // Equal counts all take the smallest size, as WordPress sizes them.
            let scale = if hi > lo {
                (*count - lo) as f64 / (hi - lo) as f64
            } else {
                0.0
            };
            let em = CLOUD_MIN_EM + scale * (CLOUD_MAX_EM - CLOUD_MIN_EM);
            let noun = if *count == 1 { "post" } else { "posts" };
            format!(
                r#"<a href="{}" style="font-size:{em:.2}em" aria-label="{} ({count} {noun})">{}</a> "#,
                site_href(href),
                escape_html(name),
                escape_html(name)
            )
        })
        .collect();
    (!items.is_empty()).then(|| wrap("p", "tag_cloud", "fp-tag-cloud", items.trim_end()))
}

/// `(name, archive href, published count)` for every term of `taxonomy` with at least one
/// published post directly in it and a live archive, in the taxonomy's pinned name order.
fn term_links<'a>(
    sources: &'a Sources,
    taxonomy: &'a str,
) -> impl Iterator<Item = (&'a str, String, usize)> + 'a {
    term_links_where(sources, taxonomy, &sources.term_counts, |_| true)
}

/// [`term_links`] over the terms `keep` accepts, counted by `counts` (direct or rolled up).
fn term_links_where<'a>(
    sources: &'a Sources,
    taxonomy: &'a str,
    counts: &'a HashMap<u64, usize>,
    keep: impl Fn(&TermEntry) -> bool + 'a,
) -> impl Iterator<Item = (&'a str, String, usize)> + 'a {
    sources
        .taxonomies
        .terms_of(taxonomy)
        .iter()
        .filter_map(move |&id| {
            let count = counts.get(&id).copied().unwrap_or(0);
            let entry = sources.taxonomies.term(id)?;
            if !keep(entry) {
                return None;
            }
            let href = sources.taxonomies.archive_href(id)?;
            (count > 0).then_some((entry.name.as_str(), href, count))
        })
}

pub(crate) fn nav_menu(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let forest = sources.menus.get(&cfg_id(config, "menu")?)?;
    let items = compose_forest(
        forest,
        &sources.index,
        &sources.taxonomies,
        sources.settings.front_page_id,
    );
    (!items.is_empty()).then(|| {
        format!(
            r#"<nav class="fp-widget-menu" data-fp-widget="nav_menu">{}</nav>"#,
            menu_list(&items)
        )
    })
}

fn menu_list(items: &[MenuItemCtx]) -> String {
    let mut out = String::from("<ul>");
    for item in items {
        out.push_str("<li>");
        let label = escape_html(&item.label);
        match &item.href {
            Some(href) => {
                let target = if item.new_tab {
                    r#" target="_blank" rel="noopener noreferrer""#
                } else {
                    ""
                };
                out.push_str(&format!(
                    r#"<a href="{}"{target}>{label}</a>"#,
                    escape_html(href)
                ));
            }
            None => out.push_str(&format!("<span>{label}</span>")),
        }
        if !item.children.is_empty() {
            out.push_str(&menu_list(&item.children));
        }
        out.push_str("</li>");
    }
    out.push_str("</ul>");
    out
}

/// Every published page, nested under its nearest published ancestor by path and listed
/// in path order. The static front page keeps its place by its own path (its child pages
/// still sit under it) and is linked at `/`.
pub(crate) fn pages(_: &WidgetConfig, sources: &Sources) -> Option<String> {
    let mut by_href: BTreeMap<&str, &ContentEntry> = BTreeMap::new();
    for page in sources.index.pages() {
        by_href.insert(page.href.as_str(), page);
    }
    if by_href.is_empty() {
        return None;
    }
    let mut children: BTreeMap<Option<&str>, Vec<&ContentEntry>> = BTreeMap::new();
    for (href, entry) in &by_href {
        children
            .entry(nearest_parent(&by_href, href))
            .or_default()
            .push(entry);
    }
    let front = sources
        .index
        .front_page_href(sources.settings.front_page_id);
    let list = page_list(&children, None, front);
    Some(format!(
        r#"<div class="fp-widget-pages" data-fp-widget="pages">{list}</div>"#
    ))
}

/// The nearest published ancestor of `/a/b/c`: the longest of `/a/b`, `/a` that is present.
fn nearest_parent<'a>(
    by_href: &BTreeMap<&'a str, &ContentEntry>,
    href: &'a str,
) -> Option<&'a str> {
    let mut cur = href;
    while let Some(cut) = cur.rfind('/').filter(|&i| i > 0) {
        cur = &cur[..cut];
        if by_href.contains_key(cur) {
            return Some(cur);
        }
    }
    None
}

fn page_list(
    children: &BTreeMap<Option<&str>, Vec<&ContentEntry>>,
    parent: Option<&str>,
    front: Option<&str>,
) -> String {
    let Some(entries) = children.get(&parent) else {
        return String::new();
    };
    let mut out = String::from("<ul>");
    for entry in entries {
        let title = if entry.title.trim().is_empty() {
            &entry.href
        } else {
            &entry.title
        };
        let href = if front == Some(entry.href.as_str()) {
            "/"
        } else {
            &entry.href
        };
        out.push_str(&format!(
            r#"<li><a href="{}">{}</a>{}</li>"#,
            site_href(href),
            escape_html(title),
            page_list(children, Some(entry.href.as_str()), front)
        ));
    }
    out.push_str("</ul>");
    out
}

/// A search box: a plain GET form to the keyword results page (`/?s=…`), as WordPress's
/// Search widget is, so it works without JavaScript and on every store
/// (`docs/design/keyword-search.md`). The field shows the configured `placeholder`; a
/// config saved before that setting existed has no key and gets the default, and an empty
/// value leaves the attribute off.
pub(crate) fn search(config: &WidgetConfig, _: &Sources) -> Option<String> {
    let placeholder = config
        .get("placeholder")
        .and_then(JsonValue::as_str)
        .unwrap_or(super::specs::SEARCH_PLACEHOLDER_DEFAULT);
    let placeholder = if placeholder.trim().is_empty() {
        String::new()
    } else {
        format!(r#" placeholder="{}""#, escape_html(placeholder))
    };
    Some(format!(
        concat!(
            r#"<form class="fp-widget-search" role="search" action="/" method="get" data-fp-widget="search">"#,
            r#"<input class="fp-widget-search__input" type="search" name="s" aria-label="Search"{placeholder}>"#,
            r#"<button class="fp-widget-search__button" type="submit">Search</button>"#,
            "</form>",
        ),
        placeholder = placeholder
    ))
}

/// The classic Meta links: sign in, and the site's two feeds.
pub(crate) fn meta(_: &WidgetConfig, _: &Sources) -> Option<String> {
    Some(wrap(
        "ul",
        "meta",
        "fp-widget-list",
        concat!(
            r#"<li><a href="/admin">Log in</a></li>"#,
            r#"<li><a href="/feed.xml">Entries feed (RSS)</a></li>"#,
            r#"<li><a href="/feed.atom">Entries feed (Atom)</a></li>"#,
        ),
    ))
}

/// One image, optionally linked and captioned. Nothing at all when the media is unset or
/// has been deleted. A link URL that fails the scheme allow-list is dropped (the image
/// still shows, unlinked).
pub(crate) fn image(config: &WidgetConfig, sources: &Sources) -> Option<String> {
    let media = sources.media.get(&cfg_id(config, "media")?)?;
    let img = format!(
        r#"<img src="{}" alt="{}" loading="lazy">"#,
        escape_html(&media.url),
        escape_html(&media.alt)
    );
    let img = match sanitize_href(cfg_str(config, "link_url")) {
        Some(href) => format!(r#"<a href="{}">{img}</a>"#, escape_html(&href)),
        None => img,
    };
    let caption = cfg_str(config, "caption").trim();
    let caption = if caption.is_empty() {
        String::new()
    } else {
        format!("<figcaption>{}</figcaption>", escape_html(caption))
    };
    Some(format!(
        r#"<figure class="fp-widget-image" data-fp-widget="image">{img}{caption}</figure>"#
    ))
}
