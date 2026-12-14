//! The Posts and Pages tables' model: the status tabs and their counts, the
//! search, and each row's cells (status pill, author, date). Pure, so it is unit
//! tested here; the table itself is drawn by `content_list`.

use super::content_trash::page_trash_warning;
use crate::api::{self, PageSummary, PostSummary};

/// A status tab above the table. All, Published, Drafts, Scheduled and Trash
/// always show; Pending and Private only while something is in them. All is
/// everything on the site or on its way there: the trash is apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum StatusTab {
    #[default]
    All,
    Published,
    Drafts,
    Scheduled,
    Pending,
    Private,
    Trash,
}

/// The status a trashed entry has.
pub(super) const TRASHED: &str = "trashed";

impl StatusTab {
    const ORDER: [StatusTab; 7] = [
        StatusTab::All,
        StatusTab::Published,
        StatusTab::Drafts,
        StatusTab::Scheduled,
        StatusTab::Pending,
        StatusTab::Private,
        StatusTab::Trash,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            StatusTab::All => "All",
            StatusTab::Published => "Published",
            StatusTab::Drafts => "Drafts",
            StatusTab::Scheduled => "Scheduled",
            StatusTab::Pending => "Pending",
            StatusTab::Private => "Private",
            StatusTab::Trash => "Trash",
        }
    }

    /// Whether an entry with the API `status` belongs under this tab.
    pub(super) fn holds(self, status: &str) -> bool {
        match self {
            StatusTab::All => status != TRASHED,
            StatusTab::Published => status == "published",
            StatusTab::Drafts => status == "draft",
            StatusTab::Scheduled => status == "scheduled",
            StatusTab::Pending => status == "pending",
            StatusTab::Private => status == "private",
            StatusTab::Trash => status == TRASHED,
        }
    }

    /// A tab always shown, whatever its count.
    fn always_shown(self) -> bool {
        matches!(
            self,
            StatusTab::All
                | StatusTab::Published
                | StatusTab::Drafts
                | StatusTab::Scheduled
                | StatusTab::Trash
        )
    }

    /// Whether the tab shows the trash rather than the site's entries: its rows
    /// can be restored or deleted, not edited.
    pub(super) fn is_trash(self) -> bool {
        self == StatusTab::Trash
    }
}

/// The tabs to show for these statuses, each with how many entries it holds.
/// The `current` tab always stays, so a filter never vanishes from under the
/// viewer when its last entry moves on.
pub(super) fn tabs<'a>(
    statuses: impl Iterator<Item = &'a str> + Clone,
    current: StatusTab,
) -> Vec<(StatusTab, usize)> {
    StatusTab::ORDER
        .into_iter()
        .map(|tab| (tab, statuses.clone().filter(|s| tab.holds(s)).count()))
        .filter(|&(tab, n)| tab.always_shown() || n > 0 || tab == current)
        .collect()
}

/// Whether an entry's title or address contains the search `query` (any case,
/// surrounding spaces ignored). An empty query matches everything.
pub(super) fn matches_query(query: &str, title: &str, address: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || title.to_lowercase().contains(&query)
        || address.to_lowercase().contains(&query)
}

/// The status pill's classes.
pub(super) fn pill_class(status: &str) -> &'static str {
    match status {
        "published" => "pill pill--published",
        "draft" => "pill pill--draft",
        "scheduled" => "pill pill--scheduled",
        "pending" => "pill pill--pending",
        TRASHED => "pill pill--trashed",
        _ => "pill pill--private",
    }
}

/// The status pill's words (the API's statuses, plus the trash's own).
fn status_words(status: &str) -> String {
    if status == TRASHED {
        "Trashed".to_owned()
    } else {
        api::status_label(status)
    }
}

/// The Date cell: for an entry with a publish date, the day (`7 Dec 2026`) over
/// its time; otherwise when it was last edited (`Edited 3d ago`).
#[derive(Clone, PartialEq, Debug)]
pub(super) struct DateCell {
    pub(super) main: String,
    pub(super) sub: String,
}

/// The Date cell of a trashed entry: when it went to the trash.
pub(super) fn trashed_cell(trashed_at: Option<i64>, now: i64) -> DateCell {
    let when = api::fmt_relative_from(trashed_at, now);
    DateCell {
        main: if when.is_empty() {
            "Trashed".to_owned()
        } else {
            format!("Trashed {when}")
        },
        sub: String::new(),
    }
}

/// The Date cell of an entry: `publish_date` is the site wall-clock
/// (`YYYY-MM-DDTHH:MM:SS`) the API sends, `updated_at` the last edit (epoch ms).
/// A draft shows its last edit even if it carries a date, since nothing went out.
pub(super) fn date_cell(
    status: &str,
    publish_date: Option<&str>,
    updated_at: Option<i64>,
    now: i64,
) -> DateCell {
    let dated = (status != "draft")
        .then_some(publish_date)
        .flatten()
        .and_then(day_and_time);
    match dated {
        Some((day, time)) => DateCell {
            main: day,
            sub: time,
        },
        None => {
            let edited = api::fmt_relative_from(updated_at, now);
            DateCell {
                main: if edited.is_empty() {
                    String::new()
                } else {
                    format!("Edited {edited}")
                },
                sub: String::new(),
            }
        }
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `2026-12-07T18:02:00` → (`7 Dec 2026`, `18:02`); `None` if malformed.
fn day_and_time(wallclock: &str) -> Option<(String, String)> {
    let (date, time) = wallclock.split_once('T')?;
    let mut parts = date.splitn(3, '-');
    let year = parts.next()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let month = MONTHS.get(month.checked_sub(1)?)?;
    let hm = time
        .get(..5)
        .filter(|hm| hm.as_bytes().get(2) == Some(&b':'))?;
    Some((format!("{day} {month} {year}"), hm.to_owned()))
}

/// One table row, precomputed so the reactive `for` body reads each field once.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Row {
    pub(super) id: u64,
    pub(super) title: String,
    /// The public address (`/slug`, or a page's nested `/parent/child`).
    pub(super) address: String,
    pub(super) pill_class: &'static str,
    pub(super) status_label: String,
    pub(super) author: String,
    pub(super) date: DateCell,
    /// The featured image's URL, or empty.
    pub(super) thumb: String,
    /// Where "View" goes: the public page, for a published entry only.
    pub(super) view_url: Option<String>,
    /// A page's tree depth (0 for posts and top-level pages), for the indent.
    pub(super) depth: u32,
    /// In the trash: the row offers Restore and Delete permanently, not Edit.
    pub(super) trashed: bool,
    /// What moving it to the trash would leave behind, asked about first (a page that
    /// is the homepage or has live children); `None`: it goes without a question.
    pub(super) trash_warning: Option<String>,
}

impl Row {
    /// The title as the table shows it (an untitled entry still needs a name to click).
    pub(super) fn shown_title(&self) -> String {
        if self.title.trim().is_empty() {
            "(no title)".to_owned()
        } else {
            self.title.clone()
        }
    }
}

struct Fields<'a> {
    id: u64,
    title: &'a str,
    address: String,
    status: &'a str,
    author: Option<&'a str>,
    publish_date: Option<&'a str>,
    updated_at: Option<i64>,
    trashed_at: Option<i64>,
    thumb: Option<&'a str>,
    depth: u32,
    trash_warning: Option<String>,
}

fn row(f: Fields<'_>, now: i64) -> Row {
    let trashed = f.status == TRASHED;
    Row {
        id: f.id,
        title: f.title.to_owned(),
        view_url: (f.status == "published").then(|| f.address.clone()),
        address: f.address,
        pill_class: pill_class(f.status),
        status_label: status_words(f.status),
        author: f.author.unwrap_or_default().to_owned(),
        date: if trashed {
            trashed_cell(f.trashed_at, now)
        } else {
            date_cell(f.status, f.publish_date, f.updated_at, now)
        },
        thumb: f.thumb.unwrap_or_default().to_owned(),
        depth: f.depth,
        trashed,
        trash_warning: f.trash_warning,
    }
}

/// The statuses of every entry of a kind, on the site and in the trash, for the
/// tab counts.
pub(super) fn statuses<'a, T: 'a>(
    live: &'a [T],
    trashed: &'a [T],
    status: impl Fn(&T) -> &str + 'a,
) -> Vec<String> {
    live.iter()
        .chain(trashed)
        .map(|e| status(e).to_owned())
        .collect()
}

/// The post rows the tab and search let through, in the server's order (most
/// recently touched first; the trash, most recently trashed first). `posts` is
/// the site's posts and `trashed` the trash's.
pub(super) fn post_rows(
    posts: &[PostSummary],
    trashed: &[PostSummary],
    tab: StatusTab,
    query: &str,
    now: i64,
) -> Vec<Row> {
    posts
        .iter()
        .chain(trashed)
        .filter(|p| tab.holds(&p.status))
        .map(|p| Fields {
            id: p.id,
            title: &p.title,
            address: format!("/{}", p.slug),
            status: &p.status,
            author: p.author.as_deref(),
            publish_date: p.publish_date.as_deref(),
            updated_at: p.updated_at,
            trashed_at: p.trashed_at,
            thumb: p.featured_media.as_ref().map(|m| m.url.as_str()),
            depth: 0,
            trash_warning: None,
        })
        .filter(|f| matches_query(query, f.title, &f.address))
        .map(|f| row(f, now))
        .collect()
}

/// The page rows the tab and search let through, in tree order (the server
/// sorts each child under its parent). Rows are indented by depth only when
/// nothing is filtered out: a filter can drop a parent, and a lone indented
/// child would read as nested under the row above it. `trashed` is the trash's
/// pages, most recently trashed first.
pub(super) fn page_rows(
    pages: &[PageSummary],
    trashed: &[PageSummary],
    tab: StatusTab,
    query: &str,
    now: i64,
) -> Vec<Row> {
    let nested = tab == StatusTab::All && query.trim().is_empty();
    pages
        .iter()
        .chain(trashed)
        .filter(|p| tab.holds(&p.status))
        .map(|p| Fields {
            id: p.id,
            title: &p.title,
            address: format!("/{}", p.path),
            status: &p.status,
            author: p.author.as_deref(),
            publish_date: p.publish_date.as_deref(),
            updated_at: p.updated_at,
            trashed_at: p.trashed_at,
            thumb: p.featured_media.as_ref().map(|m| m.url.as_str()),
            depth: if nested { p.depth } else { 0 },
            trash_warning: page_trash_warning(p.is_front_page, p.is_posts_page, p.live_children),
        })
        .filter(|f| matches_query(query, f.title, &f.address))
        .map(|f| row(f, now))
        .collect()
}

#[cfg(test)]
#[path = "content_rows_tests.rs"]
mod tests;
