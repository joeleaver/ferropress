//! A stored `Redirect` row's paths, whichever form the row was written in.
//!
//! Every row written now holds its `from_path` and `to_path` in the escaped form (see the
//! [module docs](super)) and says so with [`ESCAPED_PATHS_FIELD`] = `true`. A row written
//! before that form holds the decoded paths themselves and lacks the field. The two can't be
//! told apart by their text (`/a%25` is the escaped form of `/a%`, and also a decoded path
//! with a literal `%25` in it), so the field is what says how to read a row, and every
//! reader goes through [`StoredPaths::of_row`]; every writer stores [`StoredPaths::fields`],
//! which sets it.
//!
//! [`backfill_escaped_paths`] rewrites the older rows at start-up, so the paths stored are
//! all in one form and an exact `from_path` lookup finds them. A row it can't rewrite, or one
//! an older release writes later, is still read correctly.
//!
//! The field was added after rows existed: the embedded store's open-time reconcile adds it;
//! a remote rhypedb server needs `escaped_paths: Bool` added to its `Redirect` type before
//! this build connects.

use crate::error::{CoreError, Result};
use crate::store::RhypeStore;
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::{Destination, normalize_path, path_from_decoded};

/// The stored `Redirect` field that is `true` on a row whose paths are in the escaped form.
/// Absent (or `false`): the row's paths are the decoded paths, from before that form.
pub const ESCAPED_PATHS_FIELD: &str = "escaped_paths";

/// A redirect row's two paths, in the escaped form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPaths {
    /// The source, escaped form, normalized.
    pub from: String,
    /// Where it points.
    pub to: Destination,
}

impl StoredPaths {
    /// The paths of a stored row, read in the form it was written in; `None` when it lacks
    /// a `from_path` or `to_path` string.
    pub fn of_row(row: &Object) -> Option<StoredPaths> {
        let (Some(Value::String(from)), Some(Value::String(to))) =
            (row.get("from_path"), row.get("to_path"))
        else {
            return None;
        };
        Some(if is_escaped(row) {
            StoredPaths {
                from: normalize_path(from),
                to: Destination::from_stored(to),
            }
        } else {
            StoredPaths {
                from: path_from_decoded(from),
                to: Destination::from_decoded_stored(to),
            }
        })
    }

    /// The fields that store these paths: `from_path`, `to_path`, and
    /// [`ESCAPED_PATHS_FIELD`] = `true`. Every write of a row's paths writes all three, so
    /// a row is never half in one form.
    pub fn fields(&self) -> FieldMap {
        let mut fields = FieldMap::new();
        fields.insert("from_path".to_owned(), Value::String(self.from.clone()));
        fields.insert("to_path".to_owned(), Value::String(self.to.stored()));
        fields.insert(ESCAPED_PATHS_FIELD.to_owned(), Value::Bool(true));
        fields
    }

    /// The `from_path` text a row from before the escaped form would hold for the source
    /// `from` (escaped form): the decoded path. Equal to `from` unless the path holds a
    /// character the escaped form escapes. For finding such a row by an exact match.
    pub fn decoded_from(from: &str) -> String {
        super::decoded_path(from)
    }
}

/// Whether a stored row's paths are in the escaped form.
pub fn is_escaped(row: &Object) -> bool {
    matches!(row.get(ESCAPED_PATHS_FIELD), Some(Value::Bool(true)))
}

/// What one [`backfill_escaped_paths`] run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathBackfill {
    /// Rows still in the decoded form that were looked at.
    pub scanned: usize,
    /// Rows rewritten in the escaped form.
    pub updated: usize,
    /// Rows left as they were because their escaped source is still taken when the run ends:
    /// another row already has it in the escaped form (two rows for one path, which only a
    /// write around the API can make), or it is the old text of a row that is itself left
    /// behind. A row waiting on an old row that does move is retried, not counted here.
    /// Clashed rows are still read correctly.
    pub clashed: usize,
}

/// Rewrite every `Redirect` row stored in the decoded form (no [`ESCAPED_PATHS_FIELD`]) in
/// the escaped form. Each row's paths and its field are written in one update, so a run cut
/// short leaves every row in one form or the other, never between, and a second run touches
/// only the rows the first didn't reach. A row whose paths read the same in both forms is
/// rewritten too (only its field changes), so after one run every row says its form.
///
/// A row's escaped source can be, as text, the decoded source of another old row: `/a%41`
/// (typed `/a%2541`) escapes to `/a%2541`, which is what the row typed `/a%252541` holds
/// until it moves. The unique index on `from_path` refuses the first write while the other
/// row is unmoved, so refused rows are retried after each pass that moved something.
/// Escaping only ever lengthens a path, so these waits never form a cycle. Whatever is
/// still refused once a pass moves nothing is counted as clashed: a real duplicate, or a
/// row waiting on one.
pub async fn backfill_escaped_paths(store: &dyn RhypeStore) -> Result<PathBackfill> {
    let type_name = TypeName::from(crate::REDIRECT_TYPE);
    let mut pending: Vec<(ObjectId, StoredPaths)> = store
        .scan(&type_name)
        .await?
        .into_iter()
        .filter(|row| !is_escaped(row))
        .filter_map(|row| StoredPaths::of_row(&row).map(|paths| (row.id, paths)))
        .collect();
    let mut report = PathBackfill {
        scanned: pending.len(),
        ..PathBackfill::default()
    };
    while !pending.is_empty() {
        let attempted = pending.len();
        let mut refused = Vec::new();
        for (id, paths) in pending {
            match store.update(&type_name, id, paths.fields()).await {
                Ok(()) => report.updated += 1,
                Err(CoreError::UniqueViolation { .. }) => refused.push((id, paths)),
                Err(other) => return Err(other),
            }
        }
        if refused.len() == attempted {
            report.clashed = refused.len();
            break;
        }
        pending = refused;
    }
    Ok(report)
}

#[cfg(test)]
mod tests;
