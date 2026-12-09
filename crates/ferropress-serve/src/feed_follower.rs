//! A table follower running on a task of its own beside the regen loop.
//!
//! Some live tables (the redirect table, the media-alias table) are kept current from
//! change feeds of their own rather than from the regen loop's, so they never wait for the
//! loop's queued cache work ([`crate::redirect_feed`], [`crate::media_alias_feed`]). Each
//! runs as a [`Following`] for as long as [`ServeEngine::run_regen`] runs, and is stopped
//! when that call ends.
//!
//! A follower never stops of its own accord while its feed is open. If its feed ends or
//! its task panics while the loop is still running, its table would freeze with nothing
//! left to keep it current, so [`ServeEngine::run_regen`] ends with an error then
//! ([`Following::ended`]), the same way a dead loop is surfaced.
//!
//! [`ServeEngine::run_regen`]: crate::ServeEngine::run_regen

use std::future::Future;

use ferropress_core::error::CoreError;

/// A follower task, stopped when this is dropped.
pub(crate) struct Following {
    task: tokio::task::JoinHandle<()>,
    /// What the follower keeps current ("the redirect table"), for the error it ends with.
    table: &'static str,
}

impl Following {
    /// Spawn `follow`, the follower keeping `table` current.
    pub(crate) fn spawn(
        table: &'static str,
        follow: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        Self {
            task: tokio::spawn(follow),
            table,
        }
    }

    /// Wait for the follower to stop: its feed ended or its task panicked. Either way
    /// nothing keeps its table current any more, so this is reported as an error for the
    /// regen loop to end with.
    pub(crate) async fn ended(&mut self) -> CoreError {
        let table = self.table;
        match (&mut self.task).await {
            Ok(()) => CoreError::Unavailable(format!(
                "the change feed of {table} ended; {table} is no longer kept current"
            )),
            Err(e) => CoreError::Unavailable(format!(
                "the feed follower of {table} stopped ({e}); {table} is no longer kept current"
            )),
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Wait for the first of `followers` to stop, and return the error it ends with
/// ([`Following::ended`]). Never resolves when there are none.
pub(crate) async fn first_ended(followers: &mut [Following]) -> CoreError {
    if followers.is_empty() {
        return std::future::pending().await;
    }
    let ended = followers.iter_mut().map(|f| Box::pin(f.ended()));
    futures_util::future::select_all(ended).await.0
}
