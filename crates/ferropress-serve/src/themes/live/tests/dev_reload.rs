//! Theme development mode on an edited theme (`docs/design/theme-editing.md`, section 3.8):
//! the real theme watcher reloads the folder, the re-check it triggers rebases the stored
//! live revision onto the new files, and the instance serves what the rebase decided.

use std::path::Path;
use std::sync::Arc;

use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::*;
use crate::themes::recheck::{Backoff, recheck_after_reloads};
use crate::themes::stored::scan_folders;
use crate::themes::stored::tests::{CSS, START_CSS};
use crate::themes::watch::ThemeWatcher;

/// The text the developer's disk edit puts at the top of the home page's main block.
const DISK_MARK: &str = "EDITED-ON-DISK";

/// Write `body` to `<themes>/<THEME>/<path>` the way an editor saves: to a hidden temp file
/// beside it, then renamed over it, so the watcher never sees half a file.
fn save(themes: &Path, path: &str, body: &str) {
    let target = themes.join(THEME).join(path);
    let temp = target.with_file_name(format!(
        ".{}.tmp",
        target.file_name().expect("a file").to_string_lossy()
    ));
    std::fs::write(&temp, body).expect("write the temp file");
    std::fs::rename(&temp, &target).expect("rename it over the file");
}

/// Run the base check of the folders in `themes` again after every reload `reloaded`
/// signals, retrying a failed one, as the server does in `--theme-dev`.
fn recheck_on_reload(h: &Harness, themes: &Path, reloaded: Arc<Notify>) -> JoinHandle<()> {
    let (stored, site, dir) = (h.themes.clone(), h.site.clone(), themes.to_path_buf());
    recheck_after_reloads(reloaded, Backoff::default(), false, move || {
        let (stored, site, scan) = (stored.clone(), site.clone(), scan_folders(&dir));
        async move {
            stored
                .check_bases(&scan, None, &site)
                .await
                .iter()
                .all(|(_, result)| result.is_ok())
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_disk_edit_to_an_edited_theme_rebases_its_live_revision_and_is_served() {
    let h = Harness::embedded().await;
    select_theme(&h.store).await;
    let image = Image::new();
    // The theme's first boot: r1 is its folder, recorded as its first base.
    let first = h
        .themes
        .check_bases(&scan_folders(&image.path()), None, &h.site)
        .await;
    assert!(first.iter().all(|(_, r)| r.is_ok()), "{first:?}");
    let instance = Instance::start(&h, &image.path()).await;

    // A stored edit: r2 makes the stylesheet red, and the instance serves it.
    let red = "body { color: red; }\n";
    publish(&h, &[(CSS, red)], "Red").await;
    instance.wait_serving(2, Some(2)).await;

    let reloaded = Arc::new(Notify::new());
    let signal = Arc::clone(&reloaded);
    let _watcher = ThemeWatcher::start(instance.handle.clone(), &image.path(), move || {
        signal.notify_one()
    })
    .expect("watch the themes dir");
    let rechecks = recheck_on_reload(&h, &image.path(), reloaded);

    // The developer edits home.html on disk, a file the stored edit did not touch: the
    // rebase merges both, through the gate, as r3.
    let home = String::from_utf8(theme_files(THEME).get("home.html").unwrap().to_vec()).unwrap();
    let edited_home = home.replacen(
        "{% block main %}",
        &format!("{{% block main %}}{DISK_MARK}"),
        1,
    );
    assert_ne!(
        edited_home, home,
        "the fixture's home.html fills the main block"
    );
    save(&image.path(), "home.html", &edited_home);
    let status = instance.wait_serving(3, Some(3)).await;
    assert_eq!(status.fallback, Some(2));
    let r3 = h.themes.revision(THEME, 3).await.unwrap();
    assert_eq!(r3.source, Source::Deploy);
    assert_eq!(
        r3.deploy.as_ref().and_then(|d| d.get("merged")),
        Some(&serde_json::json!(true)),
        "a merge of the live edit onto the new files"
    );
    let disk = files_with(&[("home.html", edited_home.as_bytes())]);
    assert_eq!(
        r3.base_hash,
        Tree::of_files(&disk).hash(),
        "it sits on the disk's files"
    );
    assert_eq!(
        r3.tree,
        Tree::of_files(&files_with(&[
            ("home.html", edited_home.as_bytes()),
            (CSS, red.as_bytes()),
        ])),
        "the disk's home.html and the stored stylesheet"
    );
    let html = instance.html(&h, "/").await;
    assert!(html.contains(DISK_MARK), "the disk edit is served: {html}");
    assert_eq!(
        css_at(&instance, &css_version(&html)),
        (red.as_bytes().to_vec(), true),
        "and so is the stored edit"
    );

    // The developer now changes the stylesheet on disk too, differently from the stored
    // edit: a conflict, which waits for a person while r3 keeps serving.
    assert_ne!(START_CSS, b"body { color: blue; }\n");
    save(&image.path(), CSS, "body { color: blue; }\n");
    let pending = wait_until("the conflicting disk edit is held", || async {
        h.themes.pending_rebase(THEME).await.unwrap()
    })
    .await;
    let conflicts: Vec<&str> = pending
        .conflicts()
        .iter()
        .map(|c| c.path.as_str())
        .collect();
    assert_eq!(conflicts, [CSS]);
    assert_eq!(h.state(THEME).await.live, 3, "nothing new went live");
    assert_eq!(
        instance.status().map(|s| (s.live, s.served)),
        Some((3, Some(3)))
    );
    let html = instance.html(&h, "/").await;
    assert_eq!(css_at(&instance, &css_version(&html)).0, red.as_bytes());
    rechecks.abort();
}
