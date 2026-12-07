//! The **quick check** a draft write answers with (`write_theme_files`'s `quick_check`,
//! `docs/design/theme-editing-surface.md` section 7.2): whether the draft, as written, loads.
//!
//! It is the theme loader's own checks, the ones the gate's steps 2 to 4 report: the manifest
//! parses and keeps the theme's id, every required template is present and compiles, no
//! template reads an undeclared option, and the sample shapes render. The loader stops at its
//! first failure, so at most one load error is reported, with the id check beside it. The
//! contract checks, asset references and the site's own pages are the full gate's
//! ([`super::validate`]), which validate and publish run.
//!
//! The design calls this "manifest and compile only". The loader cannot compile a theme
//! without smoke-rendering it (a template's `{% extends %}` and `{% include %}` resolve only
//! at render), so a smoke-render failure is reported too: reporting less would answer "loads"
//! for a draft that does not.

use super::{Issue, MANIFEST, ThemeFiles, load_issue, load_theme_detailed, theme_id_issue};

/// The quick check of `draft`, a draft of theme `theme_id` (module docs). Empty when the
/// draft loads as this theme. Every issue is an error.
///
/// Loading blocks on the render pool, so it runs on Tokio's blocking threads: must be called
/// inside a Tokio runtime.
pub async fn quick_check(theme_id: &str, draft: ThemeFiles) -> Vec<Issue> {
    let theme_id = theme_id.to_owned();
    tokio::task::spawn_blocking(move || check(&theme_id, draft))
        .await
        .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
}

fn check(theme_id: &str, draft: ThemeFiles) -> Vec<Issue> {
    let manifest_text = draft
        .get(MANIFEST)
        .map(|b| String::from_utf8_lossy(b).into_owned());
    match load_theme_detailed(draft) {
        Ok(loaded) => theme_id_issue(theme_id, &loaded.id, manifest_text.as_deref())
            .into_iter()
            .collect(),
        Err(error) => vec![load_issue(&error)],
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::themes::gate::Severity;

    /// The bundled example theme's files.
    fn minimal() -> BTreeMap<String, Vec<u8>> {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
        ThemeFiles::read_dir(&dir)
            .expect("the example theme reads")
            .into_map()
    }

    fn files(map: BTreeMap<String, Vec<u8>>) -> ThemeFiles {
        ThemeFiles::new(map).expect("valid paths")
    }

    #[tokio::test]
    async fn a_theme_that_loads_as_itself_has_no_issues() {
        assert_eq!(quick_check("minimal", files(minimal())).await, Vec::new());
    }

    #[tokio::test]
    async fn a_template_that_does_not_compile_is_an_error_with_its_file_and_line() {
        let mut map = minimal();
        map.insert("single.html".to_owned(), b"line one\n{% if %}\n".to_vec());
        let issues = quick_check("minimal", files(map)).await;
        assert_eq!(issues.len(), 1, "{issues:?}");
        let issue = &issues[0];
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.check, "compile");
        assert_eq!(issue.path.as_deref(), Some("single.html"));
        assert_eq!(issue.line, Some(2));
    }

    #[tokio::test]
    async fn a_manifest_that_does_not_parse_is_an_error() {
        let mut map = minimal();
        map.insert(MANIFEST.to_owned(), b"id = \n".to_vec());
        let issues = quick_check("minimal", files(map)).await;
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].check, "manifest");
        assert_eq!(issues[0].path.as_deref(), Some(MANIFEST));
    }

    #[tokio::test]
    async fn a_renamed_theme_is_an_error_on_its_id_line() {
        let issues = quick_check("other", files(minimal())).await;
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].check, "theme-id");
        assert_eq!(issues[0].path.as_deref(), Some(MANIFEST));
        assert!(issues[0].line.is_some());
    }
}
