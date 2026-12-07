//! Theme development mode: hot reload of template, manifest and asset edits without a restart.
//!
//! Off by default; the server turns it on with `--theme-dev` (`FERROPRESS_THEME_DEV=1`). In
//! production the registry is built once at boot and never changes underneath a running site,
//! so a half-copied deploy can't be picked up mid-write.
//!
//! [`ThemeWatcher::start`] watches the themes dir recursively through the OS's change
//! notification (inotify, FSEvents, ReadDirectoryChangesW, via `notify`), so an idle server
//! does no work and a request never pays for a filesystem check. Events are debounced
//! ([`DEBOUNCE`]): an editor's save is often several writes and renames, and one re-scan after
//! the burst sees the finished file. Changes that only touch hidden paths (`.swp` files, `.git`)
//! are ignored. Each re-scan goes through [`ThemeHandle::reload_dir`], which keeps the last
//! good version of any theme whose edit does not load and logs why, the same strict load and
//! smoke render as boot. After each re-scan the watcher calls the hook it was started with
//! ([`ThemeWatcher::start`]); the server uses it to check the folders against the stored
//! themes again (`docs/design/theme-editing.md`, section 3.8), so a change on disk becomes a
//! new base and the live revision follows it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::ThemeHandle;

/// How long the themes dir must be quiet after a change before it is re-scanned.
pub const DEBOUNCE: Duration = Duration::from_millis(120);

/// A running theme watcher. Reloading stops when it is dropped, so the server holds it for its
/// whole lifetime.
pub struct ThemeWatcher {
    // Dropping the watcher drops the event sender, which ends the reload thread.
    _watcher: RecommendedWatcher,
}

impl ThemeWatcher {
    /// Watch `dir` (the themes dir: one folder per theme) and reload `handle` after every
    /// settled burst of changes under it, then call `after_reload` (on the watcher's own
    /// thread, so it should hand any slow work off). Fails if the OS watch can't be set up
    /// (for example, `dir` does not exist).
    pub fn start(
        handle: ThemeHandle,
        dir: &Path,
        after_reload: impl Fn() + Send + 'static,
    ) -> notify::Result<Self> {
        // One absolute, canonical form for the watch, the hidden-path filter and the re-scan.
        // The OS reports event paths absolute (notify absolutizes a relative watch), so a
        // relative `dir` (the server's default `./themes`) would never prefix them; the filter
        // would then judge the whole absolute path, and a hidden ancestor folder (a checkout
        // under `~/.local`, a `.tmp…` dir) would make every event look hidden.
        let dir = dir.canonicalize().map_err(notify::Error::io)?;
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(move |event| {
            // The receiver is gone only once the reload thread has exited; nothing to do then.
            let _ = tx.send(event);
        })?;
        watcher.watch(&dir, RecursiveMode::Recursive)?;
        let thread_dir = dir.clone();
        std::thread::Builder::new()
            .name("ferropress-theme-watch".to_owned())
            .spawn(move || reload_loop(&handle, &thread_dir, &rx, &after_reload))
            .map_err(notify::Error::io)?;
        tracing::info!(dir = %dir.display(), "theme development mode: reloading themes on change");
        Ok(Self { _watcher: watcher })
    }
}

/// Wait for a change, let the burst settle, re-scan and call `after_reload`; until the
/// watcher is dropped.
fn reload_loop(
    handle: &ThemeHandle,
    dir: &Path,
    rx: &mpsc::Receiver<notify::Result<notify::Event>>,
    after_reload: &dyn Fn(),
) {
    while let Ok(first) = rx.recv() {
        let mut relevant = is_relevant(&first, dir);
        loop {
            match rx.recv_timeout(DEBOUNCE) {
                Ok(event) => relevant |= is_relevant(&event, dir),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        if relevant {
            handle.reload_dir(dir);
            after_reload();
        }
    }
}

/// Whether an event can change what a theme loads: anything but a pure read, on some path that
/// is not hidden. A watcher error (an overflowed queue, say) may have hidden a real change, so
/// it counts.
fn is_relevant(event: &notify::Result<notify::Event>, dir: &Path) -> bool {
    match event {
        Err(e) => {
            tracing::warn!(error = %e, "theme watcher error; re-scanning themes");
            true
        }
        Ok(event) => {
            // An `Access` event is a read, or (inotify's `IN_CLOSE_WRITE`) the close after a
            // write; the write itself already arrived as a `Modify`, so neither is needed.
            !matches!(event.kind, EventKind::Access(_))
                && event.paths.iter().any(|p| !is_hidden(p, dir))
        }
    }
}

/// Whether `path` lies under a hidden component (one starting with `.`) below `dir`. Both are
/// absolute and canonical (see [`ThemeWatcher::start`]); a path outside `dir` is judged whole.
fn is_hidden(path: &Path, dir: &Path) -> bool {
    let rel: PathBuf = path.strip_prefix(dir).unwrap_or(path).to_path_buf();
    rel.components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_paths_are_ignored_and_visible_ones_count() {
        let dir = Path::new("/themes");
        assert!(is_hidden(Path::new("/themes/t/.base.html.swp"), dir));
        assert!(is_hidden(Path::new("/themes/.git/index"), dir));
        assert!(!is_hidden(Path::new("/themes/t/base.html"), dir));
        assert!(!is_hidden(Path::new("/themes/t/assets/css/site.css"), dir));
    }
}
