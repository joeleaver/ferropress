//! Delivering a form's actions (`docs/design/forms.md`, 4.1 and 4.2).
//!
//! Every accepted submission is stored in the same transaction as one `FormDelivery` per
//! action ([`ferropress_core::forms::initial_deliveries`]), so the store is the outbox: a
//! crash, a restart or a receiver's outage loses nothing, and retries need no other
//! queue. The [`DeliveryWorker`] runs them:
//!
//! - **Claiming.** A due delivery (`pending`, `next_attempt_at` passed) is claimed by
//!   setting it `running` with a `lease_until`, its `attempts` counted up, in a
//!   transaction guarded on the state and count it was read with. Several instances on
//!   one remote store never run the same delivery at once: exactly one claim commits.
//!   `attempts` is the fencing token: a worker records its outcome only while the row
//!   still holds its own attempt number.
//! - **An expired lease** (a crashed instance) counts as an attempt that didn't finish:
//!   the delivery goes back to `pending` after backoff, or `dead` if it was the last.
//! - **Outcomes** ([`Outcome`]): `done`; `retry`, back to `pending` after
//!   [`BACKOFF`] (with jitter, and at least a `Retry-After` the receiver asked for), or
//!   `dead` after the last attempt; `failed`, the receiver said the request itself is
//!   wrong, straight to `dead`.
//! - **A row gone meanwhile** (the owner deleted the submission): the result is dropped.
//! - **The log.** Each attempt appends `{at, outcome, status, message}` to the
//!   delivery's `log`, the last [`LOG_KEEP`] kept, each message at most
//!   [`MESSAGE_MAX`] characters. Runners never put a secret or a submission's values in a
//!   message.
//!
//! Delivery is at least once: every attempt carries the delivery's key, which a receiver
//! uses to drop repeats.
//!
//! What runs an action is an [`ActionRunner`]: the webhook's is
//! [`super::webhook::WebhookRunner`]; plugin actions (`plugin:<id>/<name>`) run through
//! the runner the plugin host gives [`DeliveryWorker::with_plugin_actions`].
//!
//! The owner's side of deliveries (a submission marked not spam, a dead delivery
//! retried, an action removed) is in [`manage`].

pub mod manage;
mod record;
mod worker;

pub use record::{DeliveryRecord, LogEntry};
pub use worker::{DeliveryWaker, DeliveryWorker, TickReport};

use std::time::Duration;

use async_trait::async_trait;
use ferropress_core::forms::FormAction;

/// The delay after each failed attempt before the next: 30 s, 2 min, 10 min, 1 h, 6 h,
/// then 24 h three times, about 3½ days in all. After the last, the delivery is dead,
/// so a delivery is attempted at most [`MAX_ATTEMPTS`] times.
pub const BACKOFF: [Duration; 8] = [
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(60 * 60),
    Duration::from_secs(6 * 60 * 60),
    Duration::from_secs(24 * 60 * 60),
    Duration::from_secs(24 * 60 * 60),
    Duration::from_secs(24 * 60 * 60),
];

/// The most attempts a delivery gets: the first, then one after each [`BACKOFF`] delay.
pub const MAX_ATTEMPTS: u32 = BACKOFF.len() as u32 + 1;

/// The longest a receiver's `Retry-After` may push the next attempt back.
pub const RETRY_AFTER_MAX: Duration = Duration::from_secs(24 * 60 * 60);

/// How many attempts a delivery's log keeps (the latest).
pub const LOG_KEEP: usize = 10;

/// The longest a log message may be, in characters.
pub const MESSAGE_MAX: usize = 500;

/// How long a claim holds a delivery. A delivery is claimed only when it starts, and
/// its runner is cut off well before ([`RUN_TIMEOUT`]), so a live worker always records
/// its outcome inside its lease.
pub const LEASE: Duration = Duration::from_secs(120);

/// The longest one attempt may run before it counts as a `retry`.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(60);

/// One attempt of one delivery, as a runner gets it.
#[derive(Debug, Clone)]
pub struct DeliveryJob {
    /// The delivery's key, `"<submission uuid>:<action id>"`: the idempotency key.
    pub key: String,
    /// Which attempt this is, from 1.
    pub attempt: u32,
    /// The form's uuid (a webhook's secret is sealed for its form and action).
    pub form_uuid: String,
    /// The action as the form holds it now: a changed config applies to deliveries not
    /// yet run.
    pub action: FormAction,
    /// What the action sends (`docs/design/forms.md`, 4.4): `{type, delivery, attempt,
    /// form, submission}`, the submission with its own definition's fields and its
    /// values.
    pub payload: serde_json::Value,
}

/// How an attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Delivered.
    Done,
    /// Try again later; `after` is the receiver's own `Retry-After`, if it gave one.
    Retry { after: Option<Duration> },
    /// The receiver refused the request itself: no further attempts.
    Failed,
}

impl Outcome {
    /// The log's name for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Done => "done",
            Outcome::Retry { .. } => "retry",
            Outcome::Failed => "failed",
        }
    }
}

/// An attempt's result, as the delivery log records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptResult {
    pub outcome: Outcome,
    /// The receiver's HTTP status, when there was one.
    pub status: Option<u16>,
    /// What happened, for the owner. Never a secret or a submission's values.
    pub message: String,
}

impl AttemptResult {
    pub fn new(outcome: Outcome, status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            outcome,
            status,
            message: message.into(),
        }
    }
}

/// Runs one kind of action.
#[async_trait]
pub trait ActionRunner: Send + Sync {
    /// Run one attempt of `job`. Every failure is an [`AttemptResult`], never a panic.
    async fn run(&self, job: &DeliveryJob) -> AttemptResult;
}

#[cfg(test)]
mod tests;
