//! Date archives: `/{yyyy}`, `/{yyyy}/{mm}` and `/{yyyy}/{mm}/{dd}` list the published posts
//! whose publish instant falls in that year, month or day — on the calendar of the site's
//! timezone (`site.timezone`), so a post published at 23:30 local time files under that local
//! day. Paged like every listing (`/2024/page/2`), and turned off by `reading.date_archives`.
//!
//! **Precedence.** A date path is tried LAST, after the permalink lookup misses: a post or page
//! whose own path is `2024` (or a page at `2024/03`) wins over the archive at that address,
//! so no slug has to be reserved for them. Term archives and the front page are claimed
//! before either. A period with no published posts is a 404 (as in WordPress), never an
//! empty archive — decided from the live [`ContentIndex`]'s publish dates before anything is
//! read from the store, because date paths are open to every crawler (`/0001` …
//! `/9999/12/31`) and an empty period is never cached.
//!
//! The envelope ([`CachedDateArchive`]) is cached under its own subtree
//! ([`DATE_ARCHIVE_CACHE_PREFIX`](crate::DATE_ARCHIVE_CACHE_PREFIX)), blunt-evicted by any
//! post change and by the settings that move its pages (posts per page, the timezone, the
//! toggle itself) — the same discipline as the term archives.

use super::*;
use crate::content_index::ContentIndex;
use crate::date_archive_cache_key;

/// A year, month or day: the period a date archive lists. Always a real calendar period
/// (`2023/02/29` does not parse).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DatePeriod {
    pub year: i32,
    pub month: Option<u8>,
    pub day: Option<u8>,
}

impl DatePeriod {
    /// The calendar month `date` falls in, or `None` when no date path can name it (a year
    /// outside 0001–9999).
    pub(crate) fn month_of(date: time::Date) -> Option<Self> {
        (1..=9999).contains(&date.year()).then(|| DatePeriod {
            year: date.year(),
            month: Some(u8::from(date.month())),
            day: None,
        })
    }

    /// Parse a trimmed path key as a date period: exactly `yyyy`, `yyyy/mm` or `yyyy/mm/dd`,
    /// zero-padded (`2024/3` is not one — every period has one canonical spelling), year
    /// 0001–9999, and a real date. `None` for anything else.
    pub(crate) fn parse(term_path: &str) -> Option<Self> {
        let mut segments = term_path.split('/');
        let year = digits(segments.next()?, 4)?;
        let month = match segments.next() {
            Some(m) => Some(digits(m, 2)?),
            None => None,
        };
        let day = match segments.next() {
            Some(d) => Some(digits(d, 2)?),
            None => None,
        };
        if segments.next().is_some() || year == 0 {
            return None;
        }
        let year = year as i32;
        let month = match month {
            None => None,
            Some(m) => Some(time::Month::try_from(u8::try_from(m).ok()?).ok()?),
        };
        if let Some(d) = day {
            time::Date::from_calendar_date(year, month?, u8::try_from(d).ok()?).ok()?;
        }
        Some(DatePeriod {
            year,
            month: month.map(u8::from),
            day: day.and_then(|d| u8::try_from(d).ok()),
        })
    }

    /// The period's canonical path key, no slashes around it: `2024`, `2024/03`, `2024/03/15`.
    pub(crate) fn path(&self) -> String {
        let mut out = format!("{:04}", self.year);
        if let Some(m) = self.month {
            out.push_str(&format!("/{m:02}"));
        }
        if let Some(d) = self.day {
            out.push_str(&format!("/{d:02}"));
        }
        out
    }

    /// Whether `date` falls in this period.
    pub(crate) fn contains(&self, date: time::Date) -> bool {
        date.year() == self.year
            && self.month.is_none_or(|m| u8::from(date.month()) == m)
            && self.day.is_none_or(|d| date.day() == d)
    }

    /// The heading: `2024`, `March 2024`, or the day in the site's date format.
    pub(crate) fn display_name(&self, settings: &SiteSettings) -> String {
        let Some(month) = self.month.and_then(|m| time::Month::try_from(m).ok()) else {
            return self.year.to_string();
        };
        let Ok(date) = time::Date::from_calendar_date(self.year, month, self.day.unwrap_or(1))
        else {
            return self.path();
        };
        let instant = date.midnight().assume_utc();
        match self.day {
            Some(_) => datefmt::format_php_date(instant, &date_only(&settings.date_format)),
            None => datefmt::format_php_date(instant, "F Y"),
        }
    }
}

/// A PHP `date()`-style format with its time-of-day and timezone tokens (and the separators
/// left dangling by them) removed, so a day archive's heading never shows a fake midnight:
/// `F j, Y g:i a` → `F j, Y`. A backslash-escaped character is kept as written. Falls back to
/// `F j, Y` if nothing of the date is left.
fn date_only(format: &str) -> String {
    const TIME_TOKENS: &[char] = &[
        'a', 'A', 'B', 'g', 'G', 'h', 'H', 'i', 's', 'u', 'v', 'e', 'I', 'O', 'P', 'p', 'T', 'Z',
        'c', 'r', 'U',
    ];
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(c);
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else if TIME_TOKENS.contains(&c) {
            // Drop the token and what leads into it: separators and escaped words
            // (`, \\a\\t g:i` → ``).
            loop {
                if escaped_last(&out) {
                    out.pop();
                    out.pop();
                } else if out.ends_with([' ', ':', ',', '-', '@']) {
                    out.pop();
                } else {
                    break;
                }
            }
        } else if out.is_empty() && matches!(c, ' ' | ':' | ',' | '-' | '@') {
            // A separator left at the front by a leading time token.
        } else {
            out.push(c);
        }
    }
    while out.ends_with([' ', ':', ',', '-', '@']) && !escaped_last(&out) {
        out.pop();
    }
    if out.chars().any(|c| c.is_ascii_alphabetic()) {
        out
    } else {
        "F j, Y".to_owned()
    }
}

/// Whether the last character of `out` was written escaped (`\\x`).
fn escaped_last(out: &str) -> bool {
    let mut rev = out.chars().rev();
    rev.next();
    rev.next() == Some('\\')
}

/// `s` as a number if it is exactly `len` ASCII digits.
fn digits(s: &str, len: usize) -> Option<u32> {
    if s.len() == len && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

/// The date archive a trimmed path key names, with its page: `2024` → (2024, 1), and
/// `2024/03/page/2` → (2024-03, 2). `None` when the key is not a date path, or date archives
/// are off.
pub(super) fn date_archive_target(
    settings: &SiteSettings,
    term_path: &str,
) -> Option<(DatePeriod, usize)> {
    if !settings.date_archives {
        return None;
    }
    if let Some(period) = DatePeriod::parse(term_path) {
        return Some((period, 1));
    }
    let (base, page) = strip_page_suffix(term_path)?;
    Some((DatePeriod::parse(base)?, page))
}

/// Whether a published post or page at the period's own path shadows this page of its
/// archive. Content wins at the exact path, and a shadowed archive serves none of its pages
/// either (its pager would lead back to the content). Page 1 needs no check here: its path
/// IS the period's, which the content lookup already answered before the archive is asked.
async fn shadowed(
    store: &Arc<dyn RhypeStore>,
    period: DatePeriod,
    page: usize,
) -> Result<bool, CoreError> {
    Ok(page > 1
        && resolve_published_entity(store, &period.path())
            .await?
            .is_some())
}

/// Build one page of a date archive. `Ok(None)` when the period has no published posts at all
/// (a 404), or `page` lies past the last one.
pub(crate) async fn build_date_archive(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    period: DatePeriod,
    page: usize,
) -> Result<Option<CachedDateArchive>, CoreError> {
    let limit = settings.posts_per_page as usize;
    let offset = limit.saturating_mul(page.saturating_sub(1));
    let mut published = published_in_period(store, settings, period).await?;
    let total = published.len();
    if total == 0 || offset >= total {
        return Ok(None);
    }
    sort_newest_first(&mut published);
    let page_slice: Vec<Object> = published.into_iter().skip(offset).take(limit).collect();
    let links = batch_row_links(store, &page_slice).await?;
    Ok(Some(CachedDateArchive {
        period,
        rows: to_cached_home_posts(store, &page_slice, &links, custom, typography(settings))
            .await?,
        total,
        page,
    }))
}

/// Whether `period` has published posts reaching `page`, answered from the live content
/// index's publish dates with no store read. This is the gate in front of every date-archive
/// build: an empty period (any of `/0001` … `/9999/12/31`, open to every crawler) is a 404
/// that is never cached, so it must cost no scan.
fn reaches_page(chrome: &Chrome<'_>, period: DatePeriod, page: usize) -> bool {
    page_reached(chrome.index, chrome.settings, period, page)
}

fn page_reached(
    index: &ContentIndex,
    settings: &SiteSettings,
    period: DatePeriod,
    page: usize,
) -> bool {
    let total = index
        .count_posts_published(|at| period.contains(datefmt::local_date(at, &settings.timezone)));
    let offset = (settings.posts_per_page as usize).saturating_mul(page.saturating_sub(1));
    offset < total
}

/// Every published post whose publish instant falls in `period` on the site's calendar.
async fn published_in_period(
    store: &Arc<dyn RhypeStore>,
    settings: &SiteSettings,
    period: DatePeriod,
) -> Result<Vec<Object>, CoreError> {
    Ok(store
        .scan(&TypeName::from(POST_TYPE))
        .await?
        .into_iter()
        .filter(is_published)
        .filter(|obj| {
            obj.get("published_at")
                .and_then(Value::as_datetime)
                .is_some_and(|at| period.contains(datefmt::local_date(at, &settings.timezone)))
        })
        .collect())
}

/// Whether a date archive serves the trimmed path key `key` (a period's path, or one of its
/// pages, `{period}/page/N`, `page/1` included): date archives are on, the period has
/// published posts reaching that page (from `index`, the live content index), and no
/// published post or page lives at `key` or, for a later page, at the period's path. The HTTP layer asks
/// this before its `/page/1` → base redirect claims `{period}/page/1`.
pub async fn is_date_archive(
    store: &Arc<dyn RhypeStore>,
    index: &ContentIndex,
    settings: &SiteSettings,
    key: &str,
) -> Result<bool, CoreError> {
    // `{period}/page/1` is the archive's own first page too (the HTTP layer 301s it to the
    // period path), so it is held exactly when the period path is.
    let key = key.strip_suffix("/page/1").unwrap_or(key);
    let Some((period, page)) = date_archive_target(settings, key) else {
        return Ok(false);
    };
    // The index answers first, so an empty period costs no store read here either.
    if !page_reached(index, settings, period, page) {
        return Ok(false);
    }
    Ok(resolve_published_entity(store, key).await?.is_none()
        && !shadowed(store, period, page).await?)
}

/// Compose a date archive's page around its live heading.
pub(super) async fn compose_date_archive(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    archive: &CachedDateArchive,
) -> Result<String, ResolveError> {
    let period = archive.period;
    let heading = ArchiveCtx {
        kind: ArchiveKind::Date,
        name: period.display_name(chrome.settings),
        description: None,
        total: archive.total,
        taxonomy: None,
        hierarchical: false,
        period: Some(PeriodCtx {
            year: period.year,
            month: period.month,
            day: period.day,
        }),
        feed: None,
    };
    let base_href = format!("/{}", period.path());
    compose_listing(
        theme,
        chrome,
        heading,
        Some(base_href),
        archive.page,
        &archive.rows,
    )
    .await
}

/// Cache-first resolution of one date-archive page, the date twin of `serve_archive`: a hit
/// (whose baked period and page match) composes with no store read; a miss builds, writes
/// through and composes. An empty period or an out-of-range page is a 404 that is never cached.
pub(super) async fn serve_date_archive(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    period: DatePeriod,
    page: usize,
) -> Resolved {
    if !reaches_page(chrome, period, page) {
        return Resolved::NotFound;
    }
    match shadowed(store, period, page).await {
        Ok(false) => {}
        Ok(true) => return Resolved::NotFound,
        Err(e) => return Resolved::Error(e.into()),
    }
    let period_path = period.path();
    let key = date_archive_cache_key(&period_path, page);
    match cache.get(&key).await {
        Ok(bytes) => match serde_json::from_slice::<CachedDateArchive>(&bytes) {
            Ok(archive) if archive.period == period && archive.page == page => {
                return found(compose_date_archive(theme, chrome, &archive).await);
            }
            Ok(_) => {
                tracing::warn!(%period_path, page, "date-archive cache entry is for another page; rebuilding");
            }
            Err(e) => {
                tracing::warn!(%period_path, page, error = %e, "date-archive cache entry not in the current format; re-rendering");
            }
        },
        Err(CoreError::NotFound { .. }) => {}
        Err(e) => {
            tracing::warn!(%period_path, page, error = %e, "date-archive cache read failed; falling back to render");
        }
    }

    match build_date_archive(store, custom, chrome.settings, period, page).await {
        Ok(Some(archive)) => {
            match serde_json::to_vec(&archive) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        tracing::warn!(%period_path, page, error = %e, "date-archive cache write-through failed; serving uncached render");
                    }
                }
                Err(e) => {
                    tracing::warn!(%period_path, page, error = %e, "could not serialize the date-archive envelope; serving uncached render");
                }
            }
            found(compose_date_archive(theme, chrome, &archive).await)
        }
        Ok(None) => Resolved::NotFound,
        Err(e) => Resolved::Error(e.into()),
    }
}

/// Resolve one date-archive page uncached — the `resolve_path` twin of [`serve_date_archive`].
pub(super) async fn resolve_date_archive(
    store: &Arc<dyn RhypeStore>,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    period: DatePeriod,
    page: usize,
) -> Resolved {
    if !reaches_page(chrome, period, page) {
        return Resolved::NotFound;
    }
    match shadowed(store, period, page).await {
        Ok(false) => {}
        Ok(true) => return Resolved::NotFound,
        Err(e) => return Resolved::Error(e.into()),
    }
    match build_date_archive(store, custom, chrome.settings, period, page).await {
        Ok(Some(archive)) => found(compose_date_archive(theme, chrome, &archive).await),
        Ok(None) => Resolved::NotFound,
        Err(e) => Resolved::Error(e.into()),
    }
}

fn found(composed: Result<String, ResolveError>) -> Resolved {
    match composed {
        Ok(html) => Resolved::Found(html),
        Err(e) => Resolved::Error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::{DatePeriod, date_only};

    fn p(year: i32, month: Option<u8>, day: Option<u8>) -> Option<DatePeriod> {
        Some(DatePeriod { year, month, day })
    }

    #[test]
    fn a_day_heading_drops_the_formats_time_of_day() {
        assert_eq!(date_only("F j, Y"), "F j, Y");
        assert_eq!(date_only("F j, Y g:i a"), "F j, Y");
        assert_eq!(date_only("Y-m-d H:i:s"), "Y-m-d");
        assert_eq!(date_only("g:i a, l jS F"), "l jS F");
        assert_eq!(
            date_only("\\a\\t Y"),
            "\\a\\t Y",
            "escaped letters are kept"
        );
        assert_eq!(date_only("H:i"), "F j, Y", "nothing of the date left");
        assert_eq!(date_only("c"), "F j, Y");
        assert_eq!(
            date_only("F j, Y \\a\\t g:i a"),
            "F j, Y",
            "an escaped lead-in word goes"
        );
        assert_eq!(
            date_only("\\D\\a\\y j"),
            "\\D\\a\\y j",
            "escaped words elsewhere stay"
        );
    }

    #[test]
    fn date_paths_parse_only_in_their_canonical_spelling() {
        assert_eq!(DatePeriod::parse("2024"), p(2024, None, None));
        assert_eq!(DatePeriod::parse("2024/03"), p(2024, Some(3), None));
        assert_eq!(DatePeriod::parse("2024/02/29"), p(2024, Some(2), Some(29)));
        for not_a_period in [
            "",
            "24",
            "02024",
            "2024/3",
            "2024/003",
            "2024/13",
            "2024/00",
            "2023/02/29",
            "2024/03/32",
            "2024/03/1",
            "2024/03/15/x",
            "0000",
            "abcd",
            "2024/ab",
            "+202",
            "2024/03/15/page/2",
            "about",
        ] {
            assert_eq!(DatePeriod::parse(not_a_period), None, "{not_a_period:?}");
        }
    }

    #[test]
    fn a_period_round_trips_through_its_path_and_contains_its_days() {
        for path in ["2024", "2024/03", "2024/03/05", "0999/12/31"] {
            assert_eq!(DatePeriod::parse(path).unwrap().path(), path);
        }
        let march = DatePeriod::parse("2024/03").unwrap();
        let day = |m, d| time::Date::from_calendar_date(2024, m, d).unwrap();
        assert!(march.contains(day(time::Month::March, 1)));
        assert!(march.contains(day(time::Month::March, 31)));
        assert!(!march.contains(day(time::Month::April, 1)));
        let march_2023 = DatePeriod::parse("2023/03").unwrap();
        assert!(!march_2023.contains(day(time::Month::March, 1)));
    }
}
