//! Theme development mode: a re-scan picks up edits, keeps the last good version of a theme
//! whose edit breaks it, and the watcher drives it with no restart.

use std::path::Path;
use std::time::{Duration, Instant};

use super::samples::sample_context;
use super::tests::write_theme;
use super::watch::ThemeWatcher;
use super::*;

fn render_home(handle: &ThemeHandle) -> String {
    handle
        .current()
        .render("home.html", &sample_context(true, serde_json::json!([])))
        .expect("home renders")
}

/// Overwrite `<themes>/<id>/base.html` with a base whose head carries `marker`.
fn write_base(themes: &Path, id: &str, marker: &str) {
    std::fs::write(
        themes.join(id).join("base.html"),
        format!(
            "<!doctype html><html><head><!--{marker}--></head>\
             <body>{{% block main %}}{{% endblock %}}</body></html>"
        ),
    )
    .unwrap();
}

/// A handle over `themes`, with theme `id` active.
fn handle_on(themes: &Path, id: &str) -> ThemeHandle {
    ThemeHandle::new(ThemeRegistry::load_dir(themes), id).expect("handle builds")
}

#[test]
fn a_reload_picks_up_a_template_edit() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "FIRST");
    let handle = handle_on(tmp.path(), "aurora");
    assert!(render_home(&handle).contains("FIRST"));

    write_base(tmp.path(), "aurora", "SECOND");
    handle.reload_dir(tmp.path());
    let html = render_home(&handle);
    assert!(html.contains("SECOND"), "{html}");
    assert_eq!(handle.current_id(), "aurora");
}

#[test]
fn a_broken_edit_keeps_the_last_good_version_until_it_is_fixed() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "GOOD");
    let handle = handle_on(tmp.path(), "aurora");

    // A syntax error: the theme no longer loads, so the last good version keeps serving and
    // the theme stays selectable.
    std::fs::write(tmp.path().join("aurora/base.html"), "{% block main %}").unwrap();
    handle.reload_dir(tmp.path());
    assert!(render_home(&handle).contains("GOOD"));
    assert!(handle.choices().iter().any(|c| c.value == "aurora"));

    // A half-saved manifest is the same: the id can't even be read, the folder still keys it.
    std::fs::write(tmp.path().join("aurora/theme.toml"), "id = ").unwrap();
    handle.reload_dir(tmp.path());
    assert!(render_home(&handle).contains("GOOD"));

    // Fixing both serves the fix.
    std::fs::write(tmp.path().join("aurora/theme.toml"), "id = \"aurora\"\n").unwrap();
    write_base(tmp.path(), "aurora", "FIXED");
    handle.reload_dir(tmp.path());
    assert!(render_home(&handle).contains("FIXED"));
}

#[test]
fn a_reload_picks_up_asset_edits_with_a_new_version() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "A");
    let css = tmp.path().join("aurora/assets/css/site.css");
    std::fs::create_dir_all(css.parent().unwrap()).unwrap();
    std::fs::write(&css, "body{color:red}").unwrap();
    std::fs::write(
        tmp.path().join("aurora/base.html"),
        "<link href=\"{{ asset_url('css/site.css') }}\">{% block main %}{% endblock %}",
    )
    .unwrap();
    let handle = handle_on(tmp.path(), "aurora");
    let (v1, _) = handle.asset("aurora", "css/site.css").unwrap();
    assert!(render_home(&handle).contains(&v1));

    std::fs::write(&css, "body{color:blue}").unwrap();
    handle.reload_dir(tmp.path());
    let (v2, asset) = handle.asset("aurora", "css/site.css").unwrap();
    assert_ne!(v1, v2);
    assert_eq!(&asset.bytes[..], b"body{color:blue}");
    let html = render_home(&handle);
    assert!(html.contains(&v2) && !html.contains(&v1), "{html}");
}

#[test]
fn a_reload_adds_new_themes_and_drops_removed_ones() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "A");
    let handle = handle_on(tmp.path(), DEFAULT_THEME);
    write_theme(tmp.path(), "borealis", "B");
    handle.reload_dir(tmp.path());
    let ids = |h: &ThemeHandle| h.choices().into_iter().map(|c| c.value).collect::<Vec<_>>();
    assert!(ids(&handle).contains(&"borealis".to_owned()));

    std::fs::remove_file(tmp.path().join("aurora/theme.toml")).unwrap();
    handle.reload_dir(tmp.path());
    assert!(!ids(&handle).contains(&"aurora".to_owned()));
}

#[test]
fn the_watcher_reloads_an_edit_without_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "BEFORE");
    let handle = handle_on(tmp.path(), "aurora");
    // The hook sees the reloaded theme: it records what the theme renders when it runs.
    let (seen_tx, seen_rx) = std::sync::mpsc::channel::<String>();
    let seen_handle = handle.clone();
    let _watcher = ThemeWatcher::start(handle.clone(), tmp.path(), move || {
        let _ = seen_tx.send(render_home(&seen_handle));
    })
    .expect("watcher starts");

    write_base(tmp.path(), "aurora", "AFTER");
    let hooked = seen_rx
        .recv_timeout(Duration::from_millis(1500))
        .expect("the hook runs after the reload");
    assert!(
        hooked.contains("AFTER"),
        "the hook runs once the edit is loaded: {hooked}"
    );
    let deadline = Instant::now() + Duration::from_millis(1500);
    while !render_home(&handle).contains("AFTER") {
        assert!(
            Instant::now() < deadline,
            "the edit was not picked up within 1.5s"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A re-scan smoke-renders every folder without holding the `writer` lock: a scan stalled on
/// one folder (here its `base.html` is a FIFO, so reading it blocks until the test writes it)
/// leaves every other writer free, and publishes what it scanned once it ends.
#[cfg(unix)]
#[test]
fn a_stalled_rescan_leaves_the_writer_lock_free() {
    use std::sync::mpsc;

    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "aurora", "FIRST");
    let handle = handle_on(tmp.path(), "aurora");
    let base = tmp.path().join("aurora/base.html");
    std::fs::remove_file(&base).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(&base)
        .status()
        .expect("run mkfifo");
    assert!(made.success(), "mkfifo failed");

    // Opening the FIFO to write returns once the scan opens it to read: the scan is then
    // stalled on it until the test writes the file and closes it.
    let (reading_tx, reading) = mpsc::channel();
    let (go, go_rx) = mpsc::channel::<()>();
    let fifo = base.clone();
    let feeder = std::thread::spawn(move || {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(&fifo)
            .expect("open the FIFO to write");
        reading_tx.send(()).unwrap();
        go_rx.recv().unwrap();
        file.write_all(
            b"<!doctype html><html><head><!--SECOND--></head>\
              <body>{% block main %}{% endblock %}</body></html>",
        )
        .expect("write the FIFO");
    });
    let scanning = handle.clone();
    let dir = tmp.path().to_path_buf();
    let scan = std::thread::spawn(move || scanning.reload_dir(&dir));
    reading
        .recv_timeout(Duration::from_secs(10))
        .expect("the scan reads the folder");

    // While the scan is stalled, another writer switches the theme and back.
    let (switched_tx, switched) = mpsc::channel();
    let writer = handle.clone();
    std::thread::spawn(move || {
        writer.swap_to(DEFAULT_THEME);
        let away = writer.rendered_id();
        writer.swap_to("aurora");
        switched_tx.send(away).unwrap();
    });
    let away = switched
        .recv_timeout(Duration::from_secs(10))
        .expect("a writer goes ahead while the scan is stalled");
    assert_eq!(away, DEFAULT_THEME);
    assert!(!scan.is_finished(), "the scan is still stalled");
    assert!(render_home(&handle).contains("FIRST"));

    go.send(()).unwrap();
    feeder.join().unwrap();
    scan.join().expect("the scan ends");
    assert!(render_home(&handle).contains("SECOND"));
}
