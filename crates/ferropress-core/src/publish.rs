//! The publish date: when a Post or Page first went public.
//!
//! `published_at` is what the public site orders the home page, archives and
//! feeds by, and the date it prints on a post. It follows WordPress's rule: it
//! is stamped on the FIRST transition into [`Status::Published`] (creating an
//! entry directly as Published counts) and never moves after that. Re-saving a
//! published entry, editing it, or unpublishing and publishing it again all
//! keep the original date.
//!
//! An editor may also pick the date (WordPress's "Publish immediately" vs a chosen
//! date): an earlier one backdates the entry, a later one SCHEDULES it — a publish
//! with a future date is stored as [`Status::Scheduled`] and goes live at that
//! instant (`ferropress-serve`'s scheduled publisher).
//!
//! The pieces live here so every writer shares them:
//!   * [`resolve_publish`] — the admin post/page create and save handlers: the
//!     editor's date choice + requested status → the status and date to store
//!     (stamping the first publish as above).
//!   * [`stamp_first_publish`] — the same first-publish stamp for writers with no
//!     date choice (the CLI `post` command), on the field map it is about to store.
//!   * [`backfill_published_at`] — the idempotent repair for rows written
//!     before the stamp existed: a Published row with no `published_at` gets
//!     its `created_at`. Run on every server start and by `migrate`.

use crate::error::Result;
use crate::query::{Compare, FilterSpec};
use crate::status::Status;
use crate::store::RhypeStore;
use crate::value::{FieldMap, Object, TypeName, Value};
use crate::{PAGE_TYPE, POST_TYPE};

/// The field the publish date is stored in (epoch millis, `Value::DateTime`).
pub const PUBLISHED_AT: &str = "published_at";

/// The content types that carry a publish date.
pub const DATED_TYPES: [&str; 2] = [POST_TYPE, PAGE_TYPE];

/// The stored publish date of `obj`, if it has one.
pub fn published_at(obj: &Object) -> Option<i64> {
    obj.get(PUBLISHED_AT).and_then(Value::as_datetime)
}

/// Add `published_at = now` to `fields` when this write publishes an entry for
/// the first time: the new status is [`Status::Published`] and the stored row
/// (`current`; `None` on create) has no publish date yet. Otherwise `fields` is
/// left alone, so an existing date is never overwritten and a draft never gets
/// one.
pub fn stamp_first_publish(
    fields: &mut FieldMap,
    new_status: Status,
    current: Option<&Object>,
    now: i64,
) {
    if new_status == Status::Published && current.and_then(published_at).is_none() {
        fields.insert(PUBLISHED_AT.to_owned(), Value::DateTime(now));
    }
}

/// The editor's publish-date choice on a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateChoice {
    /// Leave the stored date as it is (the request didn't touch it).
    Keep,
    /// "Publish immediately": no chosen date; a publish is dated when it happens.
    Clear,
    /// This instant (epoch millis): past backdates, future schedules.
    At(i64),
}

/// What a create/save stores, from [`resolve_publish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishResolution {
    /// The status to store: the requested one, except that a publish with a future
    /// date is `Scheduled` and a schedule whose date has come is `Published`.
    pub status: Status,
    /// The publish date the entry has after the write.
    pub published_at: Option<i64>,
    /// Whether the REQUEST changed the date (a chosen date or a cleared one that
    /// differs from the stored date). The first-publish stamp is not a change: it is
    /// the server dating a publish, which needs no more than the publish itself.
    pub date_changed: bool,
    /// Whether `published_at` must be written (it differs from the stored value).
    write: bool,
}

impl PublishResolution {
    /// Add the resolved `status` and, when it moved, `published_at` (a `Null` clears
    /// it) to the field map being stored.
    pub fn write_into(&self, fields: &mut FieldMap) {
        fields.insert(
            "status".to_owned(),
            Value::String(self.status.as_str().to_owned()),
        );
        if self.write {
            let date = self.published_at.map_or(Value::Null, Value::DateTime);
            fields.insert(PUBLISHED_AT.to_owned(), date);
        }
    }
}

/// Why [`resolve_publish`] refused a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishDateError {
    /// `Scheduled` was asked for with no date to publish at.
    ScheduledWithoutDate,
}

impl std::fmt::Display for PublishDateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ScheduledWithoutDate => f.write_str("choose a date to schedule it for"),
        }
    }
}

/// Resolve a create/save's status and publish date from the `requested` status, the
/// editor's date `choice`, the stored row (`current`; `None` on create) and `now`.
///
/// * A date in the future with `Published` or `Scheduled` requested → `Scheduled`;
///   a date at or before `now` (or none) → `Published`. So "Publish" with a future
///   date schedules, and "Schedule" with a date that has already come publishes.
/// * `Scheduled` with the date cleared (`Clear`, "Publish immediately") publishes
///   now, whatever the entry's current status; `Scheduled` keeping a date it
///   doesn't have is refused.
/// * Every other status is stored as requested, keeping the chosen date (a draft may
///   carry the date it will publish at).
/// * A `Published` result with no date is dated `now` (the first-publish stamp).
pub fn resolve_publish(
    requested: Status,
    choice: DateChoice,
    current: Option<&Object>,
    now: i64,
) -> std::result::Result<PublishResolution, PublishDateError> {
    let stored = current.and_then(published_at);
    let chosen = match choice {
        DateChoice::Keep => stored,
        DateChoice::Clear => None,
        DateChoice::At(at) => Some(at),
    };
    let status = match (requested, chosen) {
        (Status::Published | Status::Scheduled, Some(at)) if at > now => Status::Scheduled,
        (Status::Published | Status::Scheduled, Some(_)) => Status::Published,
        // "Publish immediately" on a scheduled entry: the editor still sends the
        // status it shows, so a cleared date is what asks for the publish now.
        (Status::Scheduled, None) if choice == DateChoice::Clear => Status::Published,
        (Status::Scheduled, None) => return Err(PublishDateError::ScheduledWithoutDate),
        (other, _) => other,
    };
    let published_at = match (status, chosen) {
        (Status::Published, None) => Some(now),
        (_, date) => date,
    };
    Ok(PublishResolution {
        status,
        published_at,
        date_changed: chosen != stored,
        write: published_at != stored,
    })
}

/// What one [`backfill_published_at`] run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublishBackfill {
    /// Published rows (posts and pages) that were looked at.
    pub scanned: usize,
    /// Rows that had no `published_at` and were given their `created_at`.
    pub updated: usize,
    /// Rows that had no `published_at` AND no `created_at`, so no date could
    /// be inferred; left as they are (they keep sorting last).
    pub undatable: usize,
}

/// Give every Published post and page that lacks a `published_at` its
/// `created_at`. Drafts and other non-published rows are never touched, nor is
/// a row that already has a date, so a second run changes nothing.
pub async fn backfill_published_at(store: &dyn RhypeStore) -> Result<PublishBackfill> {
    let mut report = PublishBackfill::default();
    for type_name in DATED_TYPES {
        let ty = TypeName::from(type_name);
        let rows = store
            .filter(FilterSpec {
                type_name: ty.clone(),
                field: "status".to_owned(),
                op: Compare::Eq,
                value: Value::String(Status::Published.as_str().to_owned()),
                limit: None,
            })
            .await?;
        for row in rows {
            report.scanned += 1;
            if published_at(&row).is_some() {
                continue;
            }
            let Some(created) = row.get("created_at").and_then(Value::as_datetime) else {
                report.undatable += 1;
                continue;
            };
            let mut patch = FieldMap::new();
            patch.insert(PUBLISHED_AT.to_owned(), Value::DateTime(created));
            store.update(&ty, row.id, patch).await?;
            report.updated += 1;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::ObjectId;

    fn row(published: Option<i64>) -> Object {
        let mut fields = FieldMap::new();
        if let Some(ms) = published {
            fields.insert(PUBLISHED_AT.to_owned(), Value::DateTime(ms));
        }
        Object {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(1),
            fields,
        }
    }

    #[test]
    fn creating_as_published_stamps_now() {
        let mut f = FieldMap::new();
        stamp_first_publish(&mut f, Status::Published, None, 42);
        assert_eq!(f.get(PUBLISHED_AT), Some(&Value::DateTime(42)));
    }

    #[test]
    fn first_publish_of_an_undated_row_stamps_now() {
        let mut f = FieldMap::new();
        stamp_first_publish(&mut f, Status::Published, Some(&row(None)), 42);
        assert_eq!(f.get(PUBLISHED_AT), Some(&Value::DateTime(42)));
    }

    #[test]
    fn an_existing_date_is_never_moved() {
        let mut f = FieldMap::new();
        stamp_first_publish(&mut f, Status::Published, Some(&row(Some(7))), 42);
        assert_eq!(f.get(PUBLISHED_AT), None, "the stored date must stand");
    }

    const NOW: i64 = 1_000;

    fn resolve(
        requested: Status,
        choice: DateChoice,
        stored: Option<i64>,
    ) -> std::result::Result<PublishResolution, PublishDateError> {
        resolve_publish(requested, choice, Some(&row(stored)), NOW)
    }

    #[test]
    fn a_future_date_schedules_a_publish_and_a_past_one_backdates_it() {
        let r = resolve(Status::Published, DateChoice::At(NOW + 1), None).unwrap();
        assert_eq!(
            (r.status, r.published_at),
            (Status::Scheduled, Some(NOW + 1))
        );
        assert!(r.date_changed);
        let r = resolve(Status::Published, DateChoice::At(NOW - 500), None).unwrap();
        assert_eq!(
            (r.status, r.published_at),
            (Status::Published, Some(NOW - 500))
        );
        // "Schedule" for a moment that has already come publishes.
        let r = resolve(Status::Scheduled, DateChoice::At(NOW), None).unwrap();
        assert_eq!(r.status, Status::Published);
        // Re-dating a live post into the future takes it off until then.
        let r = resolve(Status::Published, DateChoice::At(NOW + 9), Some(NOW - 9)).unwrap();
        assert_eq!(r.status, Status::Scheduled);
    }

    #[test]
    fn keep_holds_the_stored_date_and_publish_immediately_stamps_now() {
        let r = resolve(Status::Published, DateChoice::Keep, Some(7)).unwrap();
        assert_eq!(
            (r.status, r.published_at, r.date_changed),
            (Status::Published, Some(7), false)
        );
        let mut f = FieldMap::new();
        r.write_into(&mut f);
        assert_eq!(
            f.get(PUBLISHED_AT),
            None,
            "an unmoved date is not rewritten"
        );

        // A scheduled draft whose date is kept stays scheduled.
        let r = resolve(Status::Published, DateChoice::Keep, Some(NOW + 1)).unwrap();
        assert_eq!(r.status, Status::Scheduled);

        // Publish immediately: the chosen date goes and the publish is dated now.
        let r = resolve(Status::Published, DateChoice::Clear, Some(NOW + 1)).unwrap();
        assert_eq!(
            (r.status, r.published_at, r.date_changed),
            (Status::Published, Some(NOW), true)
        );
        // The editor shows a scheduled entry as Scheduled, and sends that status
        // with the cleared date: that too publishes now.
        let r = resolve(Status::Scheduled, DateChoice::Clear, Some(NOW + 1)).unwrap();
        assert_eq!(
            (r.status, r.published_at, r.date_changed),
            (Status::Published, Some(NOW), true)
        );
    }

    #[test]
    fn a_draft_keeps_a_chosen_date_or_clears_it() {
        let r = resolve(Status::Draft, DateChoice::At(NOW + 1), None).unwrap();
        assert_eq!((r.status, r.published_at), (Status::Draft, Some(NOW + 1)));
        let r = resolve(Status::Draft, DateChoice::Clear, Some(NOW + 1)).unwrap();
        let mut f = FieldMap::new();
        r.write_into(&mut f);
        assert_eq!(
            f.get(PUBLISHED_AT),
            Some(&Value::Null),
            "a cleared date is removed"
        );
        assert_eq!(f.get("status"), Some(&Value::String("draft".to_owned())));
    }

    #[test]
    fn scheduling_needs_a_date() {
        assert_eq!(
            resolve(Status::Scheduled, DateChoice::Keep, None),
            Err(PublishDateError::ScheduledWithoutDate)
        );
    }

    #[test]
    fn non_published_statuses_get_no_date() {
        for status in [
            Status::Draft,
            Status::Pending,
            Status::Private,
            Status::Scheduled,
            Status::Trashed,
        ] {
            let mut f = FieldMap::new();
            stamp_first_publish(&mut f, status, None, 42);
            assert_eq!(f.get(PUBLISHED_AT), None, "{status:?} must not be dated");
        }
    }
}
