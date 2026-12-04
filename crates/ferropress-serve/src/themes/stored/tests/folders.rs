//! Theme folders for the boot and rebase scenarios: versions of the fixture theme as a
//! deploy's image would carry them, and booting an instance on one.

use std::time::Duration;

use super::super::{BootReport, Draft, FolderScan, FolderTheme, LocalThemes, Revision, Tree};
use super::{Harness, THEME, edited, theme_files, write};
use crate::themes::files::ThemeFiles;

/// The fixture theme as first deployed.
pub(crate) fn v1() -> ThemeFiles {
    theme_files(THEME)
}

/// `files` with each `(path, body)` written, or deleted where `body` is `None`.
pub(crate) fn changed(files: &ThemeFiles, edits: &[(&str, Option<&str>)]) -> ThemeFiles {
    let mut map = files.clone().into_map();
    for (path, body) in edits {
        match body {
            Some(body) => map.insert((*path).to_owned(), body.as_bytes().to_vec()),
            None => map.remove(*path),
        };
    }
    ThemeFiles::new(map).expect("a valid tree")
}

/// The fixture theme's `path` with edit number `n` (a template comment the gate passes).
pub(crate) fn edit(path: &str, n: u32) -> String {
    edited(THEME, path, n)
}

/// The fixture theme's original `path`.
pub(crate) fn original(path: &str) -> String {
    String::from_utf8(v1().get(path).expect("the theme has the file").to_vec())
        .expect("a UTF-8 template")
}

/// A folder of the fixture theme holding `files`.
pub(crate) fn folder(files: &ThemeFiles) -> FolderTheme {
    FolderTheme {
        theme_id: THEME.to_owned(),
        name: format!("The {THEME} theme"),
        dir: format!("/srv/themes/{THEME}").into(),
        files: files.clone(),
    }
}

/// The base hash of `files`.
pub(crate) fn hash(files: &ThemeFiles) -> String {
    Tree::of_files(files).hash()
}

/// What an instance whose themes dir holds the fixture theme as `files` keeps from its scan.
pub(crate) fn local(files: &ThemeFiles) -> LocalThemes {
    LocalThemes::from_scan(&FolderScan {
        loaded: vec![folder(files)],
        failed: Vec::new(),
    })
}

impl Harness {
    /// Boot an instance whose folder for the fixture theme holds `files`, with build stamp
    /// `built_at`. Each boot starts at least two milliseconds after the last, as images do:
    /// "earlier" (section 3.4, step 3) is the order bases became newest, in milliseconds.
    pub(crate) async fn boot(&self, files: &ThemeFiles, built_at: Option<i64>) -> BootReport {
        tokio::time::sleep(Duration::from_millis(2)).await;
        self.themes
            .check_base(&folder(files), built_at, &self.site)
            .await
            .expect("the base check")
    }

    /// Write `path` with `text` into the draft (starting one if there is none).
    pub(crate) async fn draft_write(&self, path: &str, text: &str) -> Draft {
        let version = self
            .themes
            .draft(THEME)
            .await
            .unwrap()
            .map_or(0, |d| d.version);
        self.themes
            .write_files(&self.admin, THEME, version, &[write(path, text)])
            .await
            .expect("write the draft")
    }

    /// Publish the draft at its current version as Ada in the admin.
    pub(crate) async fn publish_draft(&self) -> Revision {
        let draft = self.themes.draft(THEME).await.unwrap().expect("a draft");
        self.themes
            .publish(&self.admin, THEME, draft.version, "edit", &self.site)
            .await
            .expect("publish")
            .revision
    }

    /// Publish a live edit of `path` to `text`.
    pub(crate) async fn publish_edit(&self, path: &str, text: &str) -> Revision {
        self.draft_write(path, text).await;
        self.publish_draft().await
    }
}
