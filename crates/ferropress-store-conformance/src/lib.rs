//! # ferropress-store-conformance
//!
//! One behavioural suite for the `RhypeStore` port (and the plugin host's sync
//! ports), run against both rhypedb adapters so they cannot drift apart:
//!
//!   * `tests/embedded.rs` runs every case on a fresh `EmbeddedStore` in a temp
//!     dir — always, as part of `cargo test --workspace`;
//!   * `tests/remote.rs` runs the same cases on a `RemoteStore` connected to a
//!     real `rhypedb-server` child process ([`server::RhypedbServer`]) on a
//!     temp data dir and ephemeral ports — behind the explicit `remote` feature,
//!     which CI enables (a missing server binary then fails, never skips).
//!
//! The cases ([`cases`]) take the store as a trait object and assert only the
//! port's contract. Behaviour that legitimately differs by adapter (the remote
//! gaps named in `ferropress-store-remote`'s docs, the embedded store's write
//! origins) is pinned by adapter-specific tests in the two test files.

pub mod cases;
pub mod proxy;
pub mod remote_feed;
pub mod server;

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::BoxStream;

use ferropress_core::query::FeedEvent;
use ferropress_core::value::{FieldMap, Value};

/// How long a case waits for one change-feed event before failing.
pub const FEED_TIMEOUT: Duration = Duration::from_secs(15);

/// Build a [`FieldMap`] from `(name, value)` pairs.
pub fn fields<const N: usize>(pairs: [(&str, Value); N]) -> FieldMap {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// A `String` value.
pub fn s(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// The next feed event, failing the case if none arrives within
/// [`FEED_TIMEOUT`] or the stream ends.
pub async fn next_event(feed: &mut BoxStream<'static, FeedEvent>) -> FeedEvent {
    match tokio::time::timeout(FEED_TIMEOUT, feed.next()).await {
        Ok(Some(event)) => event,
        Ok(None) => panic!("the change feed ended; it must never end while the store lives"),
        Err(_) => panic!("no change-feed event within {FEED_TIMEOUT:?}"),
    }
}

/// Assert no feed event arrives within `wait`.
pub async fn assert_quiet(feed: &mut BoxStream<'static, FeedEvent>, wait: Duration) {
    if let Ok(event) = tokio::time::timeout(wait, feed.next()).await {
        panic!("expected no change-feed event, got {event:?}");
    }
}
