//! A theme folder the server fails to check (every smoke render stalls: a zero wall-clock
//! limit) is the host's failure, not the folder's: the registry and the base check's scan
//! record it as such, and a later scan serves it once the host recovers.

use std::path::Path;
use std::time::Duration;

use ferropress_theme::SandboxLimits;

use super::samples::sample_context;
use super::stored::scan_folders_within;
use super::tests::write_theme;
use super::*;

/// Limits under which every smoke render stalls.
fn stalling() -> SandboxLimits {
    SandboxLimits {
        render_wall_time: Duration::ZERO,
        ..SandboxLimits::default()
    }
}

fn render_home(handle: &ThemeHandle) -> String {
    handle
        .current()
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .expect("home renders")
}

/// A folder that does not compile: it fails on its own account, before any smoke render.
fn write_broken_theme(themes: &Path, id: &str) {
    write_theme(themes, id, "BROKEN");
    std::fs::write(themes.join(id).join("base.html"), "{% block main %}").unwrap();
}

/// The configured theme's folder stalls at boot, so the default serves. Scanning again while
/// the host still stalls changes nothing; once it recovers, the folder serves, as configured.
#[test]
fn a_folder_the_host_stalls_at_boot_is_served_once_it_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA");
    let registry = ThemeRegistry::load_dir_within(tmp.path(), stalling());
    assert_eq!(
        registry.host_failed_folders().collect::<Vec<_>>(),
        [tmp.path().join("aurora")]
    );
    let handle = ThemeHandle::new(registry, "aurora").expect("the handle builds");
    assert_eq!(
        handle.rendered_id(),
        DEFAULT_THEME,
        "the default serves meanwhile"
    );
    assert!(handle.has_host_failed_folders());

    handle.set_folder_limits(stalling());
    assert!(
        !handle.retry_host_failed_folders(tmp.path()),
        "still stalled"
    );
    assert_eq!(handle.rendered_id(), DEFAULT_THEME);

    handle.set_folder_limits(SandboxLimits::default());
    assert!(
        handle.retry_host_failed_folders(tmp.path()),
        "the host recovered"
    );
    assert!(!handle.has_host_failed_folders());
    assert_eq!(handle.rendered_id(), "aurora");
    assert!(render_home(&handle).contains("AURORA"));
}

/// A folder that fails on its own account is not the host's failure: it is not scanned
/// again for it, and a scan of a dir with no stalled folder leaves the handle as it is.
#[test]
fn a_folder_that_fails_on_its_own_account_is_not_retried() {
    let tmp = tempfile::tempdir().unwrap();
    write_broken_theme(tmp.path(), "broken");
    let registry = ThemeRegistry::load_dir_within(tmp.path(), stalling());
    assert_eq!(registry.host_failed_folders().count(), 0);
    let handle = ThemeHandle::new(registry, "broken").expect("the handle builds");
    assert!(!handle.has_host_failed_folders());
    assert!(handle.retry_host_failed_folders(tmp.path()));
    assert_eq!(handle.rendered_id(), DEFAULT_THEME);
}

/// A folder the base check's scan finds stalled is a failed folder marked as the host's
/// failure; one that fails on its own account is not; once the host recovers, the stalled
/// one loads.
#[test]
fn the_base_check_scan_tells_a_stalled_folder_from_a_broken_one() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "AURORA");
    write_broken_theme(tmp.path(), "broken");

    let stalled = scan_folders_within(tmp.path(), stalling());
    assert!(stalled.loaded.is_empty(), "{:?}", stalled.loaded);
    let failed: Vec<_> = stalled
        .failed
        .iter()
        .map(|f| (f.theme_id.as_deref(), f.host))
        .collect();
    assert_eq!(failed, [(Some("aurora"), true), (Some("broken"), false)]);
    assert!(stalled.host_failed());

    let recovered = scan_folders_within(tmp.path(), SandboxLimits::default());
    let loaded: Vec<_> = recovered
        .loaded
        .iter()
        .map(|f| f.theme_id.as_str())
        .collect();
    assert_eq!(loaded, ["aurora"]);
    assert!(!recovered.host_failed());
}
