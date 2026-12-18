//! Reading a post or page out of the export: which items are imported, and each one's
//! status, slug, publish date and fingerprint, with what changes on the way reported.

use std::collections::BTreeMap;

use ferropress_import::report::{Level, Subject};
use ferropress_import::wxr::{Item, PostDate};
use time::PrimitiveDateTime;

use super::super::ledger::{Did, Hasher};
use super::super::{Run, decode_slug, subject};
use crate::admin::publish_date::DateEdit;

/// What an imported item becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Post,
    Page,
}

impl Kind {
    pub(super) fn ledger_kind(self) -> &'static str {
        match self {
            Kind::Post => "post",
            Kind::Page => "page",
        }
    }

    pub(super) fn type_name(self) -> &'static str {
        match self {
            Kind::Post => ferropress_core::POST_TYPE,
            Kind::Page => ferropress_core::PAGE_TYPE,
        }
    }
}

/// One post or page to import.
pub(in crate::import) struct Entry<'e> {
    pub item: &'e Item,
    pub kind: Kind,
    pub subject: Subject,
    /// The Ferropress status it is written with (`trashed` items are written as drafts,
    /// then moved to the trash).
    pub status: &'static str,
    pub trashed: bool,
    pub slug: String,
    pub date: DateEdit,
    pub fingerprint: String,
}

/// The posts and pages of the export, in export order, with what their mapping
/// changes reported.
pub(super) fn select<'e>(run: &mut Run<'e>, zone: &str) -> Vec<Entry<'e>> {
    let mut out = Vec::new();
    for item in &run.export.items {
        let kind = match item.post_type.as_str() {
            "post" => Kind::Post,
            "page" => Kind::Page,
            _ => continue,
        };
        let Some((status, trashed)) = status_of(&item.status) else {
            // Auto-drafts and revisions are the editor's scratch copies.
            run.ledger.count(kind.ledger_kind(), Did::Skipped);
            continue;
        };
        let subject = subject(item);
        let status = if item.password.is_empty() {
            status
        } else if matches!(status, "published" | "scheduled") {
            run.push(
                Level::Warning,
                "password_removed",
                &subject,
                "password-protected; Ferropress has no per-post passwords, so it is private",
            );
            "private"
        } else {
            run.push(
                Level::Warning,
                "password_removed",
                &subject,
                "had a password; Ferropress has no per-post passwords, so it was dropped",
            );
            status
        };
        if item.sticky {
            run.push(
                Level::Note,
                "sticky_dropped",
                &subject,
                "sticky in WordPress; Ferropress has no sticky posts yet",
            );
        }
        out.push(Entry {
            item,
            kind,
            subject,
            status,
            trashed,
            slug: slug_of(item, kind),
            date: date_of(&item.date, zone),
            fingerprint: fingerprint(item),
        });
    }
    out
}

/// The Ferropress status for a WordPress one, and whether the item is in the trash.
/// `None` for the statuses not imported (`auto-draft`, `inherit`).
fn status_of(wp: &str) -> Option<(&'static str, bool)> {
    Some(match wp {
        "publish" => ("published", false),
        "future" => ("scheduled", false),
        "draft" => ("draft", false),
        "pending" => ("pending", false),
        "private" => ("private", false),
        "trash" => ("draft", true),
        _ => return None,
    })
}

/// The slug: WordPress's, decoded; for a draft never named, one from the title, else
/// `post-<id>` / `page-<id>`.
fn slug_of(item: &Item, kind: Kind) -> String {
    // WordPress renames a trashed entry's slug `<slug>__trashed` and keeps the slug it
    // had as `_wp_desired_post_slug`.
    let raw = if item.status == "trash" {
        item.meta("_wp_desired_post_slug")
            .unwrap_or_else(|| item.slug.trim_end_matches("__trashed"))
    } else {
        &item.slug
    };
    let slug = decode_slug(raw);
    if !slug.is_empty() && !slug.contains('/') && !slug.chars().any(char::is_whitespace) {
        return slug;
    }
    let title = ferropress_import::content::plain_text(&item.title);
    ferropress_core::slugify(&title)
        .unwrap_or_else(|| format!("{}-{}", kind.ledger_kind(), item.id))
}

/// The publish date on the site's clock: the GMT date in the site's zone; an
/// unscheduled draft (no GMT date) keeps its local date as written; no date at all
/// keeps none.
pub(super) fn date_of(date: &PostDate, zone: &str) -> DateEdit {
    if let Some(gmt) = date.gmt {
        let millis = (gmt.assume_utc().unix_timestamp_nanos() / 1_000_000) as i64;
        return DateEdit::At(ferropress_serve::wallclock::format_local(millis, zone));
    }
    match date.local {
        Some(local) => DateEdit::At(wall_clock(local)),
        None => DateEdit::Keep,
    }
}

/// `2024-03-01T09:30:00`.
pub(crate) fn wall_clock(at: PrimitiveDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// Meta that is the WordPress editor's bookkeeping (who had it open and when) or a cache. Not
/// content, so not in the fingerprint and not reported.
fn is_bookkeeping(key: &str) -> bool {
    matches!(
        key,
        "_edit_lock"
            | "_edit_last"
            | "_pingme"
            | "_encloseme"
            | "_wp_desired_post_slug"
            | "_wp_old_date"
    ) || key.starts_with("_wp_trash_meta_")
        // oEmbed response caches, one per embedded URL.
        || key.starts_with("_oembed_")
}

/// Meta the import reads.
fn is_read(key: &str) -> bool {
    matches!(
        key,
        "_thumbnail_id" | "_wp_old_slug" | "footnotes" | "_wp_page_template"
    )
}

/// The fingerprint of an item: every source field the post is made from, in a fixed
/// order, so the same item always hashes alike.
fn fingerprint(item: &Item) -> String {
    let mut h = Hasher::new("item");
    h.str(&item.post_type)
        .str(&item.title)
        .str(&item.link)
        .str(&item.creator)
        .str(&item.content)
        .str(&item.excerpt)
        // Scheduled → live is WordPress publishing it, not an edit.
        .str(if item.status == "future" {
            "publish"
        } else {
            &item.status
        })
        .str(&item.slug)
        .str(&date_key(&item.date))
        .u64(item.parent)
        .i64(i64::from(item.menu_order))
        .str(&item.password)
        .bool(item.sticky);
    let mut terms: Vec<String> = item
        .terms
        .iter()
        .map(|t| format!("{}\u{1f}{}\u{1f}{}", t.domain, t.slug, t.name))
        .collect();
    terms.sort();
    h.strs(&terms);
    let mut meta: Vec<String> = item
        .meta
        .iter()
        .filter(|m| !is_bookkeeping(&m.key))
        .map(|m| format!("{}\u{1f}{}", m.key, m.value))
        .collect();
    meta.sort();
    h.strs(&meta);
    // Only a closed item adds to the hash, so an open one keeps the fingerprint it had before
    // comments could be closed, and a re-run updates (or, when edited here, reports) only the
    // entries WordPress closed. No status is as good as open: it changes nothing here.
    if item.comments_open() == Some(false) {
        h.str("comments closed");
    }
    h.finish()
}

fn date_key(d: &PostDate) -> String {
    format!(
        "{}|{}",
        d.gmt.map(wall_clock).unwrap_or_default(),
        d.local.map(wall_clock).unwrap_or_default()
    )
}

/// The meta keys no Ferropress field reads, once per key with how many items had it.
pub(super) fn report_unread_meta(run: &mut Run<'_>, entries: &[Entry<'_>]) {
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    for e in entries {
        let mut seen: Vec<&str> = Vec::new();
        for m in &e.item.meta {
            if is_bookkeeping(&m.key) || is_read(&m.key) || seen.contains(&m.key.as_str()) {
                continue;
            }
            seen.push(&m.key);
            *keys.entry(&m.key).or_default() += 1;
        }
    }
    for (key, n) in keys {
        run.report.push(
            Level::Note,
            "meta_skipped",
            Subject::new("meta", None, key),
            format!("on {n} post(s) or page(s); Ferropress has no field for it"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn statuses_map_and_scratch_copies_are_skipped() {
        assert_eq!(status_of("future"), Some(("scheduled", false)));
        assert_eq!(status_of("trash"), Some(("draft", true)));
        assert_eq!(status_of("auto-draft"), None);
        assert_eq!(status_of("inherit"), None);
    }

    #[test]
    fn dates_are_the_gmt_instant_on_the_site_clock_or_the_local_wall_clock() {
        let both = PostDate {
            local: Some(datetime!(2024-03-01 10:30:00)),
            gmt: Some(datetime!(2024-03-01 09:30:00)),
        };
        assert_eq!(
            date_of(&both, "UTC"),
            DateEdit::At("2024-03-01T09:30:00".to_owned())
        );
        let draft = PostDate {
            local: Some(datetime!(2024-03-01 10:30:00)),
            gmt: None,
        };
        assert_eq!(
            date_of(&draft, "UTC"),
            DateEdit::At("2024-03-01T10:30:00".to_owned())
        );
        assert_eq!(date_of(&PostDate::default(), "UTC"), DateEdit::Keep);
    }

    #[test]
    fn slugs_are_decoded_and_made_when_missing() {
        let mut item = Item {
            id: 7,
            slug: "caf%c3%a9".to_owned(),
            ..Item::default()
        };
        assert_eq!(slug_of(&item, Kind::Post), "café");
        item.slug.clear();
        item.title = "Hello &amp; World".to_owned();
        assert_eq!(slug_of(&item, Kind::Post), "hello-world");
        item.title.clear();
        assert_eq!(slug_of(&item, Kind::Page), "page-7");
        item.status = "trash".to_owned();
        item.slug = "old-news__trashed".to_owned();
        assert_eq!(slug_of(&item, Kind::Post), "old-news");
    }
}
