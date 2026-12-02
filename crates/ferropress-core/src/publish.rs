//! The publish date: when a Post or Page first went public.
//!
//! `published_at` is what the public site orders the home page, archives and
//! feeds by, and the date it prints on a post. It follows WordPress's rule: it
//! is stamped on the FIRST transition into [`Status::Published`] (creating an
//! entry directly as Published counts) and never moves after that. Re-saving a
//! published entry, editing it, or unpublishing and publishing it again all
//! keep the original date.
//!
//! Two pieces live here so every writer shares them:
//!   * [`stamp_first_publish`] — called by each write path that can set a
//!     status (the admin post/page create and save handlers, the CLI `post`
//!     command) on the field map it is about to store.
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
