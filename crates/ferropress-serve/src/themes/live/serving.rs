//! One request's view of the live theme, with the fallback engine (theme-editing design,
//! section 4.4): a page the live revision's templates fail to render is rendered again with
//! the fallback revision, logged, and counted for the admin.

use std::sync::Arc;

use ferropress_core::store::RhypeStore;
use ferropress_render::CustomBlockRenderer;
use ferropress_theme::{ThemeEngine, ThemeError};

use super::failures::FailureLog;
use crate::analytics::with_analytics;
use crate::cache::RenderTicket;
use crate::content::{
    Chrome, FormResult, ResolveError, Resolved, SearchPage, excerpt_chars_of, form_result_fallback,
    not_found_fallback, render_theme_form_result, render_theme_not_found, render_theme_search,
    search_fallback, serve_path,
};

/// The fallback engine a [`Serving`] holds: the live revision's parent (section 4.4).
#[derive(Clone)]
pub(crate) struct FallbackEngine {
    pub(crate) engine: Arc<ThemeEngine>,
    pub(crate) revision: u64,
}

/// The live theme as one request renders it, read atomically from
/// [`ThemeHandle::serving`](crate::themes::ThemeHandle::serving): the live engine, the
/// fallback engine if the rendered theme holds one, and which revisions they are. A publish
/// on any instance swaps the handle's engines; a request holding a `Serving` finishes on
/// the engines it started with.
#[derive(Clone)]
pub struct Serving {
    pub(crate) live: Arc<ThemeEngine>,
    pub(crate) fallback: Option<FallbackEngine>,
    /// The theme actually rendered (the requested id, or the built-in default).
    pub(crate) theme_id: String,
    /// The stored revision `live` was built from; `None` for a folder theme with no stored
    /// lineage and for the built-in.
    pub(crate) revision: Option<u64>,
    pub(crate) failures: Arc<FailureLog>,
}

impl Serving {
    /// The live engine, for renders that must show the live revision's own error rather
    /// than fall back (the admin's post preview).
    pub fn engine(&self) -> &Arc<ThemeEngine> {
        &self.live
    }

    /// The id of the theme rendered.
    pub fn theme_id(&self) -> &str {
        &self.theme_id
    }

    /// The stored revision served as live, if the rendered theme has a stored lineage.
    pub fn revision(&self) -> Option<u64> {
        self.revision
    }

    /// The revision a failing render falls back to, if one is held.
    pub fn fallback_revision(&self) -> Option<u64> {
        self.fallback.as_ref().map(|f| f.revision)
    }

    /// The public page at `path`: [`serve_path`] with the live engine, falling back for a
    /// template fault (see [`ThemeError::is_template_fault`]), with the site's analytics
    /// snippet in the head of a page found ([`crate::analytics`]). If the fallback fails
    /// too, its error is the result, as a live failure is without one.
    pub async fn serve_path(
        &self,
        store: &Arc<dyn RhypeStore>,
        cache: &RenderTicket,
        custom: &dyn CustomBlockRenderer,
        chrome: &Chrome<'_>,
        path: &str,
    ) -> Resolved {
        match self.serve_themed(store, cache, custom, chrome, path).await {
            Resolved::Found(html) => {
                Resolved::Found(with_analytics(html, chrome.settings.analytics.as_ref()))
            }
            other => other,
        }
    }

    /// [`serve_path`](Self::serve_path) before the analytics snippet is added.
    async fn serve_themed(
        &self,
        store: &Arc<dyn RhypeStore>,
        cache: &RenderTicket,
        custom: &dyn CustomBlockRenderer,
        chrome: &Chrome<'_>,
        path: &str,
    ) -> Resolved {
        let live = serve_path(store, cache, &self.live, custom, chrome, path).await;
        let Resolved::Error(ResolveError::Theme(error)) = &live else {
            return live;
        };
        let Some(fallback) = self.fallback_for(error, path) else {
            return live;
        };
        // The page's content was built (and cached) by the first attempt, so the retry only
        // composes it again.
        serve_path(store, cache, &fallback.engine, custom, chrome, path).await
    }

    /// The themed not-found page for `path`: the live theme's `404.html`, the fallback's if
    /// the live one has a template fault, and core's own not-found document when the theme
    /// ships none or neither renders; with the site's analytics snippet in its head, as
    /// every public page has ([`crate::analytics`]).
    pub async fn render_not_found(&self, chrome: &Chrome<'_>, path: &str) -> String {
        let html = self.themed_not_found(chrome, path).await;
        with_analytics(html, chrome.settings.analytics.as_ref())
    }

    /// [`render_not_found`](Self::render_not_found) before the analytics snippet is added.
    async fn themed_not_found(&self, chrome: &Chrome<'_>, path: &str) -> String {
        match render_theme_not_found(&self.live, chrome, path).await {
            None => not_found_fallback(chrome.settings),
            Some(Ok(html)) => html,
            Some(Err(error)) => {
                if let Some(fallback) = self.fallback_for(&error, path)
                    && let Some(Ok(html)) =
                        render_theme_not_found(&fallback.engine, chrome, path).await
                {
                    return html;
                }
                tracing::error!(%path, error = %error, "theme 404.html failed to render; serving the core fallback");
                not_found_fallback(chrome.settings)
            }
        }
    }

    /// A form's result page, answering a post to `path`: the live theme's `form.html`, the
    /// fallback's if the live one has a template fault, and core's own result page when the
    /// theme ships none or neither renders; with the site's analytics snippet in its head, as
    /// every public page has ([`crate::analytics`]).
    pub async fn render_form_result(
        &self,
        chrome: &Chrome<'_>,
        path: &str,
        result: &FormResult,
    ) -> String {
        let html = self.themed_form_result(chrome, path, result).await;
        with_analytics(html, chrome.settings.analytics.as_ref())
    }

    /// [`render_form_result`](Self::render_form_result) before the analytics snippet is added.
    async fn themed_form_result(
        &self,
        chrome: &Chrome<'_>,
        path: &str,
        result: &FormResult,
    ) -> String {
        match render_theme_form_result(&self.live, chrome, result).await {
            None => form_result_fallback(chrome.settings, result),
            Some(Ok(html)) => html,
            Some(Err(error)) => {
                if let Some(fallback) = self.fallback_for(&error, path)
                    && let Some(Ok(html)) =
                        render_theme_form_result(&fallback.engine, chrome, result).await
                {
                    return html;
                }
                tracing::error!(%path, error = %error, "theme form.html failed to render; serving the core fallback");
                form_result_fallback(chrome.settings, result)
            }
        }
    }

    /// A page of keyword-search results (`/?s=…`): the live theme's `search.html`, the
    /// fallback's if the live one has a template fault, and core's own results page when the
    /// theme ships none or neither renders; with the site's analytics snippet in its head, as
    /// every public page has ([`crate::analytics`]).
    pub async fn render_search(&self, chrome: &Chrome<'_>, page: SearchPage<'_>) -> String {
        let html = self.themed_search(chrome, page).await;
        with_analytics(html, chrome.settings.analytics.as_ref())
    }

    /// [`render_search`](Self::render_search) before the analytics snippet is added.
    async fn themed_search(&self, chrome: &Chrome<'_>, page: SearchPage<'_>) -> String {
        const PATH: &str = "/?s=";
        let excerpt_chars = excerpt_chars_of(&self.live);
        match render_theme_search(&self.live, chrome, page).await {
            None => search_fallback(chrome, page, excerpt_chars),
            Some(Ok(html)) => html,
            Some(Err(error)) => {
                if let Some(fallback) = self.fallback_for(&error, PATH)
                    && let Some(Ok(html)) =
                        render_theme_search(&fallback.engine, chrome, page).await
                {
                    return html;
                }
                tracing::error!(error = %error, "theme search.html failed to render; serving the core fallback");
                search_fallback(chrome, page, excerpt_chars)
            }
        }
    }

    /// The fallback to render `path` with after the live engine failed with `error`, having
    /// logged and counted the failure; `None` when the failure is not the templates' or no
    /// fallback is held.
    fn fallback_for(&self, error: &ThemeError, path: &str) -> Option<&FallbackEngine> {
        if !error.is_template_fault() {
            return None;
        }
        let fallback = self.fallback.as_ref()?;
        // A theme holds a fallback only while it serves a stored revision.
        let revision = self.revision?;
        tracing::error!(
            theme = %self.theme_id,
            revision,
            fallback = fallback.revision,
            %path,
            error = %error,
            "the live theme revision failed to render; serving its fallback revision",
        );
        self.failures.record(
            &self.theme_id,
            revision,
            fallback.revision,
            path,
            &error.to_string(),
        );
        Some(fallback)
    }
}
