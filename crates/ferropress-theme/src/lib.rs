//! # ferropress-theme
//!
//! The MiniJinja host that renders a page's *chrome* (head, nav, layout, footer)
//! around content that has **already** been turned into HTML by
//! [`ferropress_render`]. This is the second half of the one-shared-renderer
//! invariant: blocks become HTML in exactly one place (`ferropress-render`), and
//! templates here only position the resulting string — they never see blocks.
//!
//! ## Sandbox
//!
//! Themes are authored by untrusted third parties, so the template host is
//! sandboxed. MiniJinja gives us the in-engine guards ([`set_recursion_limit`],
//! autoescape, a restricted function set); Ferropress owns the out-of-engine
//! guards (a wall-clock render budget enforced on a worker thread, and an
//! output-size cap). The recursion limit and output cap are wired here; the
//! worker-thread timeout harness is tracked as a TODO below.
//!
//! [`set_recursion_limit`]: minijinja::Environment::set_recursion_limit

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use minijinja::{AutoEscape, Environment};
use serde::Serialize;
use thiserror::Error;

/// Limits the theme sandbox enforces on untrusted templates.
#[derive(Debug, Clone)]
pub struct SandboxLimits {
    /// Hard cap on template include/macro recursion (MiniJinja in-engine guard).
    pub recursion_limit: usize,
    /// Wall-clock budget for a single render (enforced by the worker-thread
    /// harness — see the TODO in [`ThemeEngine::render`]).
    pub render_timeout: Duration,
    /// Maximum size of a rendered page, in bytes. Larger output is rejected.
    pub max_output_bytes: usize,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            recursion_limit: 64,
            render_timeout: Duration::from_millis(250),
            max_output_bytes: 8 * 1024 * 1024,
        }
    }
}

/// Errors raised while rendering page chrome.
#[derive(Debug, Error)]
pub enum ThemeError {
    /// The underlying MiniJinja template failed to parse or render.
    #[error("template error: {0}")]
    Template(#[from] minijinja::Error),
    /// The rendered page exceeded the sandbox output cap.
    #[error("rendered output exceeded the {limit}-byte sandbox cap")]
    OutputTooLarge { limit: usize },
    // TODO: a `Timeout` variant once the worker-thread render budget is enforced.
}

/// Convenience result alias for this crate.
pub type Result<T> = std::result::Result<T, ThemeError>;

/// A sandboxed MiniJinja host that owns a set of theme templates and renders
/// page chrome around pre-rendered content.
pub struct ThemeEngine {
    env: Environment<'static>,
    limits: SandboxLimits,
}

impl ThemeEngine {
    /// Build a theme host with the given sandbox limits, applying the in-engine
    /// guards MiniJinja supports.
    pub fn new(limits: SandboxLimits) -> Self {
        let mut env = Environment::new();
        env.set_recursion_limit(limits.recursion_limit);
        // Autoescape is pinned to HTML UNCONDITIONALLY, for every template
        // name — never MiniJinja's own extension-keyed default (which maps
        // `.html`/`.htm`/`.xml` to `Html` and everything else to `None`).
        // Every typed ctx field (widget HTML included) reaches templates
        // through this engine, so a template registered under any other name
        // must escape identically or the whole `|safe`-boundary safety story
        // silently depends on an accident of file naming. See MF19.
        // TODO: install the function allow-list before loading untrusted
        // theme sources.
        env.set_auto_escape_callback(|_name| AutoEscape::Html);
        Self { env, limits }
    }

    /// Register a (theme-author-supplied, untrusted) template by name.
    pub fn add_template(&mut self, name: String, source: String) -> Result<()> {
        self.env.add_template_owned(name, source)?;
        Ok(())
    }

    /// Install the `asset_url(path)` template function: it maps a theme-relative asset path
    /// (`"css/site.css"`) to the public URL `urls` holds for it, and fails the render with a
    /// clear message for a path the theme does not ship. The caller (the serve layer) owns the
    /// URL scheme; this crate only exposes the lookup to templates. Installing it again
    /// replaces the previous map.
    ///
    /// The URLs are emitted as SAFE strings (not autoescaped), so a stylesheet link reads
    /// `/_fp/theme/...` rather than `&#x2f;_fp&#x2f;...`. The caller must therefore hand over
    /// only URLs free of HTML-special characters (`&`, `<`, `>`, `"`, `'`); the serve layer's
    /// are, since it percent-encodes every path segment.
    pub fn set_asset_urls(&mut self, urls: BTreeMap<String, String>) {
        let urls = Arc::new(urls);
        self.env.add_function(
            "asset_url",
            move |path: &str| -> std::result::Result<minijinja::Value, minijinja::Error> {
                urls.get(path)
                    .cloned()
                    .map(minijinja::Value::from_safe_string)
                    .ok_or_else(|| {
                        minijinja::Error::new(
                            minijinja::ErrorKind::InvalidOperation,
                            format!(
                                "asset_url: the theme has no asset {path:?} (paths are relative to \
                             the theme's assets/ folder, e.g. \"css/site.css\")"
                            ),
                        )
                    })
            },
        );
    }

    /// Install a template global `name` holding `value` (serialized once, here). Installing
    /// the same name again replaces it. Values are autoescaped like any context value.
    pub fn set_global<T: Serialize>(&mut self, name: &'static str, value: &T) {
        self.env
            .add_global(name, minijinja::Value::from_serialize(value));
    }

    /// The variables template `name` reads without defining them itself, as dotted paths
    /// (`theme_settings.layout` for `{{ theme_settings.layout }}`); `None` when no template
    /// is registered under `name`. Static: only attribute access written out in the source
    /// is seen, not a subscript with a computed key.
    pub fn referenced_variables(&self, name: &str) -> Option<HashSet<String>> {
        let template = self.env.get_template(name).ok()?;
        Some(template.undeclared_variables(true))
    }

    /// Whether a template is registered under `name` — lets a caller pick an OPTIONAL
    /// template (one a theme may omit) and fall back when it is absent, without matching
    /// on a render error.
    pub fn has_template(&self, name: &str) -> bool {
        self.env.get_template(name).is_ok()
    }

    /// Render the named template with a serializable context, enforcing the
    /// output cap.
    ///
    /// The caller shapes the context (site settings, page fields, and the
    /// already-rendered block body from `ferropress-render`); the template frames
    /// it. Any pre-rendered HTML in the context is emitted through the `| safe`
    /// filter — everything else auto-escapes UNCONDITIONALLY (every template
    /// name, not just ones ending in `.html`; see [`ThemeEngine::new`]).
    pub fn render<C: Serialize>(&self, template: &str, ctx: &C) -> Result<String> {
        // TODO: run this render on a worker thread and abort it if it exceeds
        // `self.limits.render_timeout` (MiniJinja has no internal time guard).
        let _budget = self.limits.render_timeout;

        let tmpl = self.env.get_template(template)?;
        let rendered = tmpl.render(ctx)?;

        if rendered.len() > self.limits.max_output_bytes {
            return Err(ThemeError::OutputTooLarge {
                limit: self.limits.max_output_bytes,
            });
        }
        Ok(rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct Ctx {
        x: &'static str,
    }

    /// MF19 regression: autoescape must apply to EVERY template name, not
    /// just ones MiniJinja's own extension-keyed default would recognize
    /// (`.html`/`.htm`/`.xml`). A template registered under a name with no
    /// such extension is the exact shape the old TODO left unguarded.
    #[test]
    fn autoescape_applies_regardless_of_template_name() {
        let mut engine = ThemeEngine::new(SandboxLimits::default());
        engine
            .add_template("snippet.txt".to_owned(), "{{ x }}".to_owned())
            .expect("add_template");

        let out = engine
            .render("snippet.txt", &Ctx { x: "<script>" })
            .expect("render");

        assert_eq!(out, "&lt;script&gt;");
        assert!(!out.contains("<script>"), "{out}");
    }

    /// `has_template` reports exactly the registered names — the switch the serve layer uses
    /// to fall back when a theme omits an optional template (`404.html`).
    #[test]
    fn has_template_reports_only_registered_names() {
        let mut engine = ThemeEngine::new(SandboxLimits::default());
        engine
            .add_template("404.html".to_owned(), "gone".to_owned())
            .expect("add_template");
        assert!(engine.has_template("404.html"));
        assert!(!engine.has_template("500.html"));
    }

    /// `asset_url` maps a shipped path to its URL and fails the render, naming the path, for
    /// one the theme does not ship.
    #[test]
    fn asset_url_resolves_shipped_paths_and_rejects_others() {
        let mut engine = ThemeEngine::new(SandboxLimits::default());
        engine.set_asset_urls(BTreeMap::from([(
            "css/site.css".to_owned(),
            "/_fp/theme/t/v1/css/site.css".to_owned(),
        )]));
        engine
            .add_template(
                "ok".to_owned(),
                "{{ asset_url('css/site.css') }}".to_owned(),
            )
            .expect("add_template");
        engine
            .add_template(
                "missing".to_owned(),
                "{{ asset_url('css/gone.css') }}".to_owned(),
            )
            .expect("add_template");
        assert_eq!(
            engine.render("ok", &Ctx { x: "" }).expect("render"),
            "/_fp/theme/t/v1/css/site.css"
        );
        let err = engine
            .render("missing", &Ctx { x: "" })
            .expect_err("a missing asset fails the render")
            .to_string();
        assert!(err.contains("css/gone.css"), "{err}");
    }

    /// Same assertion through a canonical `.html`-named template, so the
    /// unconditional callback is proven not to have REGRESSED the ordinary
    /// case while fixing the non-`.html` one.
    #[test]
    fn autoescape_still_applies_to_html_named_templates() {
        let mut engine = ThemeEngine::new(SandboxLimits::default());
        engine
            .add_template("page.html".to_owned(), "{{ x }}".to_owned())
            .expect("add_template");

        let out = engine
            .render("page.html", &Ctx { x: "<script>" })
            .expect("render");

        assert_eq!(out, "&lt;script&gt;");
    }
}
