//! One change feed's heartbeat row, and recognising heartbeat events.
//!
//! Each feed owns one [`FEED_HEARTBEAT_TYPE`] row, named by a random `feed`
//! token. A canary round ([`crate::canary`]) rewrites its `beat` (a counter that
//! only grows), `beat_at` (this host's wall clock) and `stale_at`, and the feed
//! watches its own subscription for that write's change event. Heartbeat events
//! of every feed, from every instance sharing the server, are plumbing: the feed
//! drops them all before applying the consumer's filter ([`is_heartbeat`]).
//!
//! **Rows of dead feeds.** A feed deletes its row when it ends
//! ([`Heartbeat::retire`]). A process that dies cannot, so each canary round
//! also deletes every row whose `stale_at` has passed ([`Heartbeat::sweep_stale`]).
//! Each row carries its own `stale_at`: the write's `beat_at` plus the WRITING
//! instance's
//! [`RemoteOptions::canary_stale_after`](crate::RemoteOptions::canary_stale_after),
//! so instances with different canary settings agree on when a row is stale
//! and never sweep each other's live rows. A row without `stale_at` (written by
//! a build from before the field) is judged by its `beat_at` and the sweeping
//! instance's own window, as every row once was. Instances sweeping
//! concurrently is harmless (a row already gone is skipped), and a live row
//! deleted by a skewed clock is recreated by its owner's next beat
//! ([`Heartbeat::write`]).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{Change, Compare, FilterSpec};
use ferropress_core::value::{FieldMap, Object, TypeName, Value};
use ferropress_schema_sdl::FEED_HEARTBEAT_TYPE;

use crate::conn::AsyncPool;
use crate::query;
use crate::retry::Idempotency;
use crate::store_impl::{done, objects, single};

/// Whether a change is a heartbeat (any feed's, from any instance).
pub(crate) fn is_heartbeat(c: &Change) -> bool {
    c.type_name.as_str() == FEED_HEARTBEAT_TYPE
}

/// The beat a heartbeat event carries, if the event is the row of the feed
/// named `token`. The event's `fields` are the row's scalar fields after the
/// write, in rhypedb's query JSON form (a u64 as a number, or as a decimal
/// string where a number would lose precision).
pub(crate) fn own_beat(c: &Change, token: &str) -> Option<u64> {
    if !is_heartbeat(c) {
        return None;
    }
    let fields = c.fields.as_ref()?.as_object()?;
    if fields.get("feed")?.as_str()? != token {
        return None;
    }
    match fields.get("beat")? {
        serde_json::Value::Number(n) => n.as_u64(),
        serde_json::Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

/// One feed's heartbeat row (see the module docs).
pub(crate) struct Heartbeat {
    pool: Arc<AsyncPool>,
    token: String,
    /// How long after a beat the row counts as a dead feed's: written into the
    /// row as `stale_at`, and the window for rows that carry none.
    stale_after: Duration,
    /// The row's id once it is known to exist.
    row: Option<u64>,
    /// The last beat number handed out.
    beat: u64,
}

impl Heartbeat {
    pub(crate) fn new(pool: Arc<AsyncPool>, stale_after: Duration) -> Self {
        Self {
            pool,
            token: uuid::Uuid::new_v4().simple().to_string(),
            stale_after,
            row: None,
            beat: 0,
        }
    }

    /// The random token naming this feed's row.
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// The number of the next beat to write. Every call hands out a new one,
    /// so the canary can say which beat it awaits before the write commits.
    pub(crate) fn next_beat(&mut self) -> u64 {
        self.beat += 1;
        self.beat
    }

    /// Write `beat` (from [`Self::next_beat`]). The row is created on first
    /// use, and recreated if it is gone (swept by an instance whose clock runs
    /// ahead). A create whose reply was lost may still have committed: its
    /// unique token then names the row, which is found and updated.
    pub(crate) async fn write(&mut self, beat: u64) -> Result<()> {
        let now = now_ms();
        let patch: FieldMap = [
            ("beat".to_owned(), Value::U64(beat)),
            ("beat_at".to_owned(), Value::DateTime(now)),
            (
                "stale_at".to_owned(),
                Value::DateTime(now.saturating_add(millis(self.stale_after))),
            ),
        ]
        .into_iter()
        .collect();
        if let Some(id) = self.row {
            let q = query::update(FEED_HEARTBEAT_TYPE, id, &patch)?;
            match self.pool.query(&q, Idempotency::Write).await {
                Ok(r) => return single("heartbeat update", r).map(|_| ()),
                Err(CoreError::NotFound { .. }) => self.row = None,
                Err(e) => return Err(e),
            }
        }
        let mut fields = patch.clone();
        fields.insert("feed".to_owned(), Value::String(self.token.clone()));
        let q = query::create(FEED_HEARTBEAT_TYPE, &fields)?;
        match self.pool.query(&q, Idempotency::Write).await {
            Ok(r) => {
                self.row = Some(single("heartbeat create", r)?.id.0);
                Ok(())
            }
            Err(CoreError::UniqueViolation { .. }) => {
                let id = self.find_own_row().await?.ok_or_else(|| {
                    CoreError::Store(format!(
                        "the heartbeat row for feed {} was reported as existing but is not found",
                        self.token
                    ))
                })?;
                let q = query::update(FEED_HEARTBEAT_TYPE, id, &patch)?;
                single(
                    "heartbeat update",
                    self.pool.query(&q, Idempotency::Write).await?,
                )?;
                self.row = Some(id);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// The id of the row holding this feed's token, if there is one.
    async fn find_own_row(&self) -> Result<Option<u64>> {
        let spec = FilterSpec {
            type_name: TypeName::from(FEED_HEARTBEAT_TYPE),
            field: "feed".to_owned(),
            op: Compare::Eq,
            value: Value::String(self.token.clone()),
            limit: Some(1),
        };
        let q = query::filter(&spec)?;
        let found = objects(
            "heartbeat lookup",
            self.pool.query(&q, Idempotency::Read).await?,
        )?;
        Ok(found.first().map(|o| o.id.0))
    }

    /// Delete every other feed's row that is stale (module docs): its
    /// `stale_at` has passed, or it has none and was not rewritten within this
    /// feed's own window. Returns how many were deleted.
    pub(crate) async fn sweep_stale(&self) -> Result<usize> {
        let now = now_ms();
        let mut stale = self.rows_before("stale_at", now).await?;
        let unmarked = self
            .rows_before("beat_at", now.saturating_sub(millis(self.stale_after)))
            .await?
            .into_iter()
            .filter(|o| matches!(o.get("stale_at"), None | Some(Value::Null)));
        stale.extend(unmarked);
        let mut deleted = 0;
        for row in stale.into_iter().filter(|o| Some(o.id.0) != self.row) {
            let q = query::delete(FEED_HEARTBEAT_TYPE, row.id.0)?;
            match self.pool.query(&q, Idempotency::Write).await {
                Ok(r) => {
                    done("heartbeat delete", r)?;
                    deleted += 1;
                }
                // Another instance swept it first.
                Err(CoreError::NotFound { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(deleted)
    }

    /// The heartbeat rows whose `field` (a `DateTime`) is before `cutoff`.
    async fn rows_before(&self, field: &str, cutoff: i64) -> Result<Vec<Object>> {
        let spec = FilterSpec {
            type_name: TypeName::from(FEED_HEARTBEAT_TYPE),
            field: field.to_owned(),
            op: Compare::Lt,
            value: Value::DateTime(cutoff),
            limit: None,
        };
        let q = query::filter(&spec)?;
        objects(
            "heartbeat sweep",
            self.pool.query(&q, Idempotency::Read).await?,
        )
    }

    /// Delete this feed's row (the feed is ending). A row already gone is fine.
    /// When the feed stopped during its first write, the row's id never came
    /// back although the create may have committed, so the row is looked up by
    /// token. (A create still in flight on an abandoned connection can commit
    /// even after that; such a row is swept as stale later.)
    pub(crate) async fn retire(&mut self) -> Result<()> {
        let id = match self.row.take() {
            Some(id) => id,
            None if self.beat == 0 => return Ok(()),
            None => match self.find_own_row().await? {
                Some(id) => id,
                None => return Ok(()),
            },
        };
        let q = query::delete(FEED_HEARTBEAT_TYPE, id)?;
        match self.pool.query(&q, Idempotency::Write).await {
            Ok(r) => done("heartbeat delete", r),
            Err(CoreError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

/// A window in milliseconds, as `DateTime` arithmetic takes it.
fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// This host's wall clock as rhypedb `DateTime` (epoch milliseconds).
fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO);
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_core::query::ChangeKind;
    use ferropress_core::value::ObjectId;

    fn event(type_name: &str, fields: serde_json::Value) -> Change {
        Change {
            version: 1,
            kind: ChangeKind::Update,
            type_name: TypeName::from(type_name),
            object_id: ObjectId(3),
            fields: Some(fields),
            origin: None,
        }
    }

    #[test]
    fn only_the_heartbeat_type_is_a_heartbeat() {
        assert!(is_heartbeat(&event(
            FEED_HEARTBEAT_TYPE,
            serde_json::json!({})
        )));
        assert!(!is_heartbeat(&event("Setting", serde_json::json!({}))));
    }

    #[test]
    fn own_beat_reads_this_feeds_row_only() {
        let ours = event(
            FEED_HEARTBEAT_TYPE,
            serde_json::json!({"feed": "abc", "beat": 7, "beat_at": "2026-12-01T00:00:00Z"}),
        );
        assert_eq!(own_beat(&ours, "abc"), Some(7));
        assert_eq!(own_beat(&ours, "other"), None);
        let as_string = event(
            FEED_HEARTBEAT_TYPE,
            serde_json::json!({"feed": "abc", "beat": "18446744073709551615"}),
        );
        assert_eq!(own_beat(&as_string, "abc"), Some(u64::MAX));
    }

    #[test]
    fn a_non_heartbeat_with_the_same_fields_is_not_a_beat() {
        let lookalike = event("Setting", serde_json::json!({"feed": "abc", "beat": 7}));
        assert_eq!(own_beat(&lookalike, "abc"), None);
    }
}
