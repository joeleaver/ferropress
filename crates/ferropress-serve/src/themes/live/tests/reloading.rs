//! Theme development mode over a stored lineage (section 3.8): a reload of the themes dir
//! changes only the theme's base, so the stored live revision keeps serving until the base
//! check rebases it, and the revision that rebase publishes is what is served next, for an
//! unedited theme (the new folder) and an edited one (the merge) alike.

use super::*;
use crate::themes::stored::tests::CSS;
use crate::themes::stored::{BootAction, RebaseOutcome, scan_folders};

/// Write `bytes` over `path` in `image`'s theme folder, as an editor saving a file does.
fn edit_on_disk(image: &Image, path: &str, bytes: &[u8]) {
    std::fs::write(image.path().join(THEME).join(path), bytes).expect("save the edit");
}

/// A harness whose site selects [`THEME`], its lineage started by the base check a server
/// runs at boot on `image` (r1 = the folder, recorded as its first base).
async fn booted(image: &Image) -> Harness {
    let h = Harness::embedded().await;
    select_theme(&h.store).await;
    let reports = h
        .themes
        .check_bases(&scan_folders(&image.path()), None, &h.site)
        .await;
    assert!(
        matches!(reports.as_slice(), [(_, Ok(r))] if matches!(r.action, BootAction::Created(_))),
        "the first boot starts the lineage: {reports:?}"
    );
    h
}

/// Run the base check the server runs after every reload of `image`, and return the
/// revision its rebase published.
async fn check_base_after_reload(h: &Harness, image: &Image) -> u64 {
    let reports = h
        .themes
        .check_bases(&scan_folders(&image.path()), None, &h.site)
        .await;
    match reports.as_slice() {
        [(theme, Ok(report))] if theme == THEME => match &report.action {
            BootAction::Rebased(RebaseOutcome::Published { revision, .. }) => revision.number,
            other => panic!("the reload's base check published nothing: {other:?}"),
        },
        other => panic!("one checked theme expected: {other:?}"),
    }
}

/// The fixture's not-found template with `line` at the start of its main block.
fn not_found_with(line: &str) -> Vec<u8> {
    let original = String::from_utf8(
        theme_files(THEME)
            .get("404.html")
            .expect("the theme has a not-found template")
            .to_vec(),
    )
    .expect("a UTF-8 template");
    let marker = "{% block main %}\n";
    assert!(original.contains(marker), "404.html has a main block");
    original
        .replacen(marker, &format!("{marker}{line}\n"), 1)
        .into_bytes()
}

/// An unedited theme follows its files: the reload alone serves nothing new, and the
/// revision the base check publishes serves the edited file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unedited_theme_serves_a_reloaded_edit_once_its_base_is_checked() {
    let image = Image::new();
    let h = booted(&image).await;
    let a = Instance::start(&h, &image.path()).await;
    let r1_home = a.html(&h, "/").await;

    let css = b"body { color: teal; }\n";
    edit_on_disk(&image, CSS, css);
    a.handle.reload_dir(&image.path());
    assert_eq!(
        a.html(&h, "/").await,
        r1_home,
        "the reload changed only the theme's base"
    );
    assert_eq!(a.status().map(|s| s.served), Some(Some(1)));

    let published = check_base_after_reload(&h, &image).await;
    let status = a.wait_serving(published, Some(published)).await;
    assert_eq!(status.load_error, None);
    let version = css_version(&a.html(&h, "/").await);
    assert_eq!(css_at(&a, &version), (css.to_vec(), true));
}

/// An edited theme serves the merge of its edits and the reloaded files, never the folder
/// as it is on disk: before the base check the published edit still serves without the disk
/// edit, and after it both show.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edited_theme_serves_the_merge_of_a_reloaded_edit() {
    let image = Image::new();
    let h = booted(&image).await;
    let a = Instance::start(&h, &image.path()).await;
    let edited_css = "body { color: red; }\n";
    let edit = publish(&h, &[(CSS, edited_css)], "Red").await;
    a.wait_serving(edit.number, Some(edit.number)).await;

    edit_on_disk(
        &image,
        "404.html",
        &not_found_with("<p>Reloaded from disk.</p>"),
    );
    a.handle.reload_dir(&image.path());
    assert!(
        !a.not_found(&h, "/nowhere")
            .await
            .contains("Reloaded from disk."),
        "the folder is the base: the published revision keeps serving"
    );
    assert_eq!(a.status().map(|st| st.served), Some(Some(edit.number)));
    let version = css_version(&a.html(&h, "/").await);
    assert_eq!(css_at(&a, &version), (edited_css.as_bytes().to_vec(), true));

    let merged = check_base_after_reload(&h, &image).await;
    let status = a.wait_serving(merged, Some(merged)).await;
    assert_eq!(status.load_error, None);
    assert!(
        a.not_found(&h, "/nowhere")
            .await
            .contains("Reloaded from disk."),
        "the merge carries the disk edit"
    );
    let version = css_version(&a.html(&h, "/").await);
    assert_eq!(
        css_at(&a, &version),
        (edited_css.as_bytes().to_vec(), true),
        "and the published edit"
    );
}
