//! Rendering a theme tree that is not live, on the site's real content: the **theme preview**
//! (`docs/design/theme-editing.md` section 4.3).
//!
//! A [`PreviewTheme`] is a draft's (or a past revision's) tree, loaded through the same
//! validating loader as a folder or a live revision, with the site's own option values, and
//! with its `asset_url`s under a prefix the caller chooses per response: the preview serves
//! those assets itself, behind the preview token, because a draft's assets are never public
//! (section 2.4). The tree is loaded and compiled once, whatever token shows it, and each
//! render runs on a copy of its engine whose `asset_url` gives that response's own URLs
//! ([`ThemeEngine::with_asset_urls`], which shares the compiled templates). Nothing is
//! substituted in the rendered page, so it holds the real URLs however a template escapes or
//! transforms them.
//! [`PreviewTheme::render`] renders one public URL with it through the uncached read path
//! ([`content::resolve_path`]), so a preview reads the store and writes nothing: no cache
//! entry, no row, nothing a visitor could ever be served.
//!
//! What a preview reports alongside the page are the problems the author can act on: a
//! render failure at its template and line, a page past the output warning, and the tree's
//! stylesheet warnings. A tree that does not load renders nothing; its load error is the
//! problem.

use std::sync::Arc;

use ferropress_core::store::RhypeStore;
use ferropress_render::CustomBlockRenderer;
use ferropress_theme::ThemeEngine;
use serde_json::{Map, Value as JsonValue};

use super::assets::{ThemeAsset, ThemeAssets};
use super::files::ThemeFiles;
use super::gate::css::css_url_warnings;
use super::gate::pages::theme_failure;
use super::gate::{Issue, OUTPUT_WARN_BYTES, SampledPage, load_issue, output_size_warning};
use super::load::load_theme_detailed;
use super::register_engine;
use crate::content::{
    self, Chrome, ResolveError, Resolved, not_found_fallback, render_theme_not_found,
};

/// A theme tree ready to render previews: its engine and its assets.
pub struct PreviewTheme {
    engine: Arc<ThemeEngine>,
    assets: Arc<ThemeAssets>,
    /// The tree's own warnings (stylesheet references), reported with every page.
    warnings: Vec<Issue>,
}

/// One previewed page: the status a visitor would get, the document when one rendered, and
/// the problems found.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewPage {
    /// 200 for a page, 404 for a path that resolves to nothing (with the theme's not-found
    /// page), 500 when the theme (or the site's content) failed to render it.
    pub status: u16,
    /// The rendered document; `None` when nothing rendered (`status` 500).
    pub html: Option<String>,
    /// The render failure, the output warning and the tree's warnings, in that order.
    pub problems: Vec<Issue>,
}

impl PreviewPage {
    /// The page for a tree that does not load: nothing rendered, the load error as its
    /// problem.
    pub fn does_not_load(problem: Issue) -> Self {
        Self {
            status: 500,
            html: None,
            problems: vec![problem],
        }
    }
}

impl PreviewTheme {
    /// Load `files`, theme `theme_id`'s tree, with the site's stored theme options
    /// `theme_values` (every `theme.*` setting, as the live theme resolves them). Its asset
    /// URLs take their prefix from each [`render`](Self::render). `Err` is the load error as a
    /// validation issue, at its file and line.
    ///
    /// The load compiles and smoke-renders the templates on the render pool, so it blocks:
    /// call it from a blocking thread.
    pub fn load(
        theme_id: &str,
        files: ThemeFiles,
        theme_values: &Map<String, JsonValue>,
    ) -> Result<Self, Issue> {
        let warnings = css_url_warnings(&files);
        let loaded = load_theme_detailed(files).map_err(|e| load_issue(&e))?;
        let values = loaded.sources.settings.resolve(theme_id, theme_values);
        let engine = register_engine(theme_id, &loaded.sources, &values)
            .map_err(|e| Issue::error("compile", format!("building the preview engine: {e}")))?;
        Ok(Self {
            engine: Arc::new(engine),
            assets: loaded.sources.assets.clone(),
            warnings,
        })
    }

    /// The asset at `path` (relative to `assets/`), if the tree ships it.
    pub fn asset(&self, path: &str) -> Option<&ThemeAsset> {
        self.assets.get(path)
    }

    /// The tree's asset version (the hash in its asset URLs).
    pub fn asset_version(&self) -> &str {
        self.assets.version()
    }

    /// Render the public URL `path` with this tree, uncached, with every asset URL under
    /// `asset_base` (`{asset_base}/{version}/{path}`; module docs).
    pub async fn render(
        &self,
        store: &Arc<dyn RhypeStore>,
        custom: &dyn CustomBlockRenderer,
        chrome: &Chrome<'_>,
        path: &str,
        asset_base: &str,
    ) -> PreviewPage {
        let page = SampledPage {
            label: "the previewed page".to_owned(),
            url: path.to_owned(),
        };
        let engine = Arc::new(
            self.engine
                .with_asset_urls(self.assets.url_map_under(asset_base)),
        );
        let (status, html, mut problems) =
            match content::resolve_path(store, &engine, custom, chrome, path).await {
                Resolved::Found(html) => (200, Some(html), Vec::new()),
                Resolved::NotFound => {
                    match render_theme_not_found(&engine, chrome, path).await {
                        // No `404.html`: core's own page answers a miss, as on the live site.
                        None => (404, Some(not_found_fallback(chrome.settings)), Vec::new()),
                        Some(Ok(html)) => (404, Some(html), Vec::new()),
                        Some(Err(e)) => {
                            (500, None, vec![theme_failure(&e, &page, Some("404.html"))])
                        }
                    }
                }
                Resolved::Error(ResolveError::Theme(e)) => {
                    (500, None, vec![theme_failure(&e, &page, None)])
                }
                Resolved::Error(ResolveError::Content(e)) => (
                    500,
                    None,
                    vec![
                        Issue::error(
                            "site-content",
                            format!("the site's content for {path} could not be loaded: {e}"),
                        )
                        .on_page(path),
                    ],
                ),
            };
        if let Some(html) = &html
            && html.len() > OUTPUT_WARN_BYTES
        {
            problems.push(output_size_warning(html.len(), path).on_page(path));
        }
        problems.extend(self.warnings.iter().cloned());
        PreviewPage {
            status,
            html,
            problems,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    fn example() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal")
    }

    #[test]
    fn a_tree_loads_with_its_assets_and_reports_a_broken_template_at_its_file() {
        let files = ThemeFiles::read_dir(&example()).unwrap();
        let theme = PreviewTheme::load("minimal", files, &Map::new()).unwrap();
        let css = theme
            .asset("css/site.css")
            .expect("the example ships its stylesheet");
        assert!(!css.bytes.is_empty());
        assert!(theme.asset("css/nope.css").is_none());
        assert!(!theme.asset_version().is_empty());

        let dir = tempfile::tempdir().unwrap();
        for entry in walk(&example()) {
            let to = dir.path().join(entry.strip_prefix(example()).unwrap());
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(&entry, to).unwrap();
        }
        std::fs::write(dir.path().join("base.html"), "{% if %}").unwrap();
        let files = ThemeFiles::read_dir(dir.path()).unwrap();
        let problem = PreviewTheme::load("minimal", files, &Map::new())
            .err()
            .expect("a template that does not compile does not load");
        assert_eq!(problem.path.as_deref(), Some("base.html"), "{problem:?}");
    }

    /// Every file under `dir`.
    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }
}
