//! One load at a time per theme, and only per theme.
//!
//! A load reads a theme's `ThemeState`, loads what it names and puts the result in the
//! handle. Two loads of one theme must not overlap, or an older read could replace a newer one
//! in the handle. Loads of different themes share nothing, so they never wait on each other:
//! a theme whose revision the host stalls (each attempt can take half a minute, every minute
//! for as long as the outage lasts, [`super::retry`]) holds up no other theme's refresh.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

/// The load lock of each theme. Cheap to share; a theme's entry lives only while someone
/// holds or waits for its lock.
#[derive(Debug, Default)]
pub(super) struct ThemeLocks {
    locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
}

/// The right to load one theme, held until dropped.
pub(super) type ThemeLoad = OwnedMutexGuard<()>;

impl ThemeLocks {
    /// `theme_id`'s lock, made if it has none; entries nobody holds or waits for are dropped
    /// on the way, so the map holds only themes being loaded.
    fn entry(&self, theme_id: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        locks.retain(|id, lock| id == theme_id || Arc::strong_count(lock) > 1);
        Arc::clone(locks.entry(theme_id.to_owned()).or_default())
    }

    /// Wait for `theme_id`'s lock.
    pub(super) async fn lock(&self, theme_id: &str) -> ThemeLoad {
        self.entry(theme_id).lock_owned().await
    }

    /// `theme_id`'s lock if no one holds it now.
    pub(super) fn try_lock(&self, theme_id: &str) -> Option<ThemeLoad> {
        self.entry(theme_id).try_lock_owned().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_theme_locked_holds_up_only_itself() {
        let locks = ThemeLocks::default();
        let a = locks.lock("a").await;
        assert!(
            locks.try_lock("a").is_none(),
            "one load of a theme at a time"
        );
        let b = locks.try_lock("b").expect("another theme is free");
        drop(b);
        drop(a);
        let again = locks.try_lock("a").expect("free once released");
        drop(again);
        locks.entry("c");
        assert_eq!(
            locks.locks.lock().unwrap().len(),
            1,
            "only the entry just asked for is kept once nobody holds the others"
        );
    }
}
