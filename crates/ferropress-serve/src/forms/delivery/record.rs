//! A `FormDelivery` row as the worker and the owner's tools read it, and its log.

use std::time::Duration;

use ferropress_core::CoreError;
use ferropress_core::forms::DeliveryState;
use ferropress_core::value::{Object, ObjectId, Value};
use time::format_description::well_known::Rfc3339;

use super::{BACKOFF, LOG_KEEP, MESSAGE_MAX, RETRY_AFTER_MAX};
use crate::forms::FormError;

/// One attempt in a delivery's log.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LogEntry {
    /// When the attempt ended, RFC 3339 UTC.
    pub at: String,
    /// `done`, `retry` or `failed`.
    pub outcome: String,
    /// The receiver's HTTP status, if it answered.
    pub status: Option<u16>,
    /// What happened, at most [`MESSAGE_MAX`] characters.
    pub message: String,
}

impl LogEntry {
    /// An entry for an attempt that ended at `at_millis`, its message cut to
    /// [`MESSAGE_MAX`] characters.
    pub fn new(at_millis: i64, outcome: &str, status: Option<u16>, message: &str) -> Self {
        let at = crate::datefmt::millis_to_utc(at_millis)
            .format(&Rfc3339)
            .unwrap_or_default();
        let mut message: String = message
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MESSAGE_MAX)
            .collect();
        message.truncate(message.trim_end().len());
        Self {
            at,
            outcome: outcome.to_owned(),
            status,
            message,
        }
    }
}

/// A stored delivery.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryRecord {
    pub id: ObjectId,
    /// `"<submission uuid>:<action id>"`.
    pub key: String,
    /// The action's id in its form's `actions`.
    pub action: String,
    /// The action's kind when the delivery was made.
    pub kind: String,
    pub state: DeliveryState,
    /// Attempts started so far.
    pub attempts: u32,
    /// Epoch milliseconds.
    pub next_attempt_at: i64,
    pub lease_until: i64,
    /// The latest attempts, oldest first.
    pub log: Vec<LogEntry>,
    pub updated_at: i64,
}

impl DeliveryRecord {
    /// Read a `FormDelivery` row. One the service didn't write is a store error.
    pub fn from_object(row: &Object) -> Result<Self, FormError> {
        let corrupt = |field: &str| {
            FormError::Store(CoreError::Store(format!(
                "FormDelivery #{}: `{field}` is missing or malformed",
                row.id.0
            )))
        };
        let string = |field: &str| match row.get(field) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(corrupt(field)),
        };
        let time = |field: &str| {
            row.get(field)
                .and_then(Value::as_datetime)
                .ok_or_else(|| corrupt(field))
        };
        Ok(Self {
            id: row.id,
            key: string("key")?,
            action: string("action")?,
            kind: string("kind")?,
            state: DeliveryState::parse(&string("state")?).ok_or_else(|| corrupt("state"))?,
            attempts: match row.get("attempts") {
                Some(Value::U32(n)) => *n,
                _ => return Err(corrupt("attempts")),
            },
            next_attempt_at: time("next_attempt_at")?,
            lease_until: time("lease_until")?,
            log: match row.get("log") {
                Some(Value::Json(j)) => {
                    serde_json::from_value(j.clone()).map_err(|_| corrupt("log"))?
                }
                _ => return Err(corrupt("log")),
            },
            updated_at: time("updated_at")?,
        })
    }

    /// The submission uuid its key names.
    pub fn submission_uuid(&self) -> &str {
        self.key
            .rsplit_once(':')
            .map_or(self.key.as_str(), |(uuid, _)| uuid)
    }

    /// Its log with `entry` appended, the oldest dropped past [`LOG_KEEP`], as stored.
    pub(super) fn log_with(&self, entry: LogEntry) -> serde_json::Value {
        let mut log = self.log.clone();
        log.push(entry);
        let excess = log.len().saturating_sub(LOG_KEEP);
        log.drain(..excess);
        serde_json::to_value(log).expect("a log serializes")
    }
}

/// The wait before the attempt after attempt `attempt` (from 1) failed with `retry`:
/// its [`BACKOFF`] step scaled by `jitter` (a factor near 1), and never less than the
/// receiver's `retry_after` (itself capped at [`RETRY_AFTER_MAX`]). `None` when
/// `attempt` was the last.
pub(super) fn retry_delay(
    attempt: u32,
    retry_after: Option<Duration>,
    jitter: f64,
) -> Option<Duration> {
    let step = BACKOFF.get(usize::try_from(attempt).ok()?.checked_sub(1)?)?;
    let jittered = step.mul_f64(jitter);
    Some(match retry_after {
        Some(asked) => jittered.max(asked.min(RETRY_AFTER_MAX)),
        None => jittered,
    })
}

/// A random factor in 0.8..1.2, so deliveries that failed together don't all come back
/// together.
pub(super) fn jitter() -> f64 {
    use rand_core::RngCore;
    let r = rand_core::OsRng.next_u32() as f64 / u32::MAX as f64;
    0.8 + 0.4 * r
}
