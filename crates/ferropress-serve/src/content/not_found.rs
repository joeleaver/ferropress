//! The public not-found page and core's minimal status documents.
//!
//! A miss renders through the active theme's OPTIONAL `404.html` ([`NOT_FOUND_TEMPLATE`]) so a
//! visitor keeps the site's chrome (masthead, nav, search). A theme that ships no `404.html` —
//! or whose `404.html` fails at render time — gets [`status_page`], a small self-contained
//! HTML document core owns. Either way the caller answers with status 404; a 404 never turns
//! into a 500 because of the theme.

use super::*;
use crate::Chrome;
use crate::templates::NOT_FOUND_TEMPLATE;

/// The heading every not-found page carries (the theme's `title` field and the fallback's `<h1>`).
pub const NOT_FOUND_TITLE: &str = "Page not found";

/// The context `404.html` is rendered with: the shared chrome fields every template reads, plus
/// the not-found `title` and the requested `path`.
#[derive(Serialize)]
struct NotFoundCtx<'a> {
    page_title: String,
    page_description: Option<&'a str>,
    canonical: Option<&'a str>,
    site: SiteCtx<'a>,
    is_home: bool,
    preview_status: Option<&'a str>,
    nav: BTreeMap<String, Vec<MenuItemCtx>>,
    features: Features,
    widgets: &'a BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
    title: &'a str,
    /// The request path that missed, shown so the visitor can see what they asked for. Escaped
    /// by the theme engine's unconditional autoescape like every other field.
    path: &'a str,
}

/// Render the not-found page for `path` with the active theme, falling back to core's
/// [`status_page`] when the theme has no `404.html` or its render fails (the failure is logged).
/// Infallible by design: the caller always has a 404 body to send.
pub async fn render_not_found(theme: &ThemeEngine, chrome: &Chrome<'_>, path: &str) -> String {
    match render_theme_not_found(theme, chrome, path).await {
        None => not_found_fallback(chrome.settings),
        Some(Ok(html)) => html,
        Some(Err(e)) => {
            tracing::error!(%path, error = %e, "theme 404.html failed to render; serving the core fallback");
            not_found_fallback(chrome.settings)
        }
    }
}

/// The theme's own not-found page for `path`: `None` when the theme ships no `404.html`,
/// otherwise its render, error included. [`render_not_found`] falls back on either; the
/// theme-editing validation gate reports the error instead.
pub(crate) async fn render_theme_not_found(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    path: &str,
) -> Option<Result<String, ThemeError>> {
    if !theme.has_template(NOT_FOUND_TEMPLATE) {
        return None;
    }
    let mut site = SiteCtx::from(chrome.settings);
    // A miss is never a page a search engine should index, whatever the site setting says.
    site.noindex = true;
    let ctx = NotFoundCtx {
        page_title: page_title(NOT_FOUND_TITLE, chrome.settings),
        page_description: None,
        canonical: None,
        site,
        is_home: false,
        preview_status: None,
        // No nav item is "current": the requested path is not a page.
        nav: chrome.menus.compose(chrome.index, chrome.taxonomies, None),
        features: chrome.features,
        widgets: chrome.widget_areas(),
        title: NOT_FOUND_TITLE,
        path,
    };
    Some(theme.render_async(NOT_FOUND_TEMPLATE, &ctx).await)
}

/// A fully populated not-found context, serialized, for the context reference check
/// (`context_doc`): every field set, so every key path shows.
#[cfg(test)]
pub(super) fn doc_probe(
    site: SiteCtx<'_>,
    nav: BTreeMap<String, Vec<MenuItemCtx>>,
    widgets: &BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
) -> serde_json::Value {
    serde_json::to_value(NotFoundCtx {
        page_title: "Page not found — Site".to_owned(),
        page_description: Some("d"),
        canonical: Some("/x"),
        site,
        is_home: false,
        preview_status: Some("Draft"),
        nav,
        features: Features {
            search: true,
            semantic_search: true,
        },
        widgets,
        title: NOT_FOUND_TITLE,
        path: "/missing",
    })
    .expect("serializes")
}

/// Core's not-found document, for a theme without a renderable `404.html`.
pub(crate) fn not_found_fallback(settings: &SiteSettings) -> String {
    status_page(
        settings.title_or_default(),
        NOT_FOUND_TITLE,
        "Nothing is published at this address. It may have moved, or it never existed.",
    )
}

/// A minimal, self-contained HTML status document (no theme involved): the site title, a
/// heading, one line of explanation and a link to the front page, marked `noindex`. Used for
/// the not-found fallback and by the HTTP layer for error statuses where rendering the theme
/// is unsafe or meaningless (a 500 the theme may itself have caused, a 405). Every argument is
/// HTML-escaped, so a site title from settings can never inject markup.
pub fn status_page(site_title: &str, heading: &str, message: &str) -> String {
    let site = escape_html(site_title);
    let heading = escape_html(heading);
    let message = escape_html(message);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>{heading} — {site}</title>
<style>
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;
    background: #EEEFEA; color: #383B40; font: 16px/1.5 system-ui, sans-serif; }}
  main {{ max-width: 32rem; padding: 2rem 1.5rem; text-align: center; }}
  .site {{ margin: 0 0 1.5rem; font-size: .8rem; letter-spacing: .2em; text-transform: uppercase; color: #6B6F76; }}
  h1 {{ margin: 0 0 .75rem; font: 700 2rem/1.15 Georgia, serif; color: #17191C; }}
  a {{ color: #9A2E11; }}
</style>
</head>
<body>
<main>
<p class="site">{site}</p>
<h1>{heading}</h1>
<p>{message}</p>
<p><a href="/">Return to the front page</a></p>
</main>
</body>
</html>
"#
    )
}

/// Escape the five HTML-significant characters for text and attribute contexts.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WidgetBoard;

    #[test]
    fn status_page_escapes_every_argument() {
        let html = status_page("<b>Site</b> & \"co\"", "<h>", "it's <i>");
        assert!(
            html.contains("&lt;b&gt;Site&lt;/b&gt; &amp; &quot;co&quot;"),
            "{html}"
        );
        assert!(html.contains("<h1>&lt;h&gt;</h1>"), "{html}");
        assert!(html.contains("<p>it&#39;s &lt;i&gt;</p>"), "{html}");
        assert!(!html.contains("<b>Site"), "{html}");
    }

    #[tokio::test]
    async fn a_themed_404_escapes_the_requested_path() {
        let theme = default_theme().expect("default theme");
        let html = render_not_found(
            &theme,
            &Chrome {
                settings: &SiteSettings::default(),
                authors: &AuthorDirectory::default(),
                menus: &MenuSet::default(),
                index: &ContentIndex::default(),
                comment_counts: &crate::CommentCounts::default(),
                taxonomies: &TaxonomySet::default(),
                widgets: &WidgetBoard::default(),
                features: crate::Features::default(),
            },
            "/<script>alert(1)</script>",
        )
        .await;
        assert!(
            html.contains("<code>&#x2f;&lt;script&gt;alert(1)&lt;&#x2f;script&gt;</code>"),
            "{html}"
        );
        assert!(!html.contains("<script>alert(1)"), "{html}");
    }
}
