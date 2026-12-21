//! A form's result page (`docs/design/forms.md`, 2.6): what a visitor sees after posting a
//! form without JavaScript (the enhancer shows the same answers in place).
//!
//! It renders through the active theme's OPTIONAL `form.html` ([`FORM_RESULT_TEMPLATE`]), so
//! the visitor keeps the site's chrome, with the shared chrome fields plus `form_result`. A
//! theme without one, or whose `form.html` fails at render time, gets [`form_result_fallback`],
//! core's small self-contained page, as a missing `404.html` gets the not-found fallback. The
//! caller (form intake) picks the HTTP status; this only renders.

use super::*;
use crate::Chrome;
use crate::templates::FORM_RESULT_TEMPLATE;
use ferropress_render::Html;

/// What happened to a submission, as `form_result.status` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FormResultStatus {
    /// Accepted.
    Sent,
    /// Some fields were wrong: the form is shown again with the errors.
    Invalid,
    /// The form takes no submissions.
    Closed,
    /// Too many submissions from this client: try again shortly.
    Limited,
    /// Refused outright (another site's post, too large, the wrong type).
    Refused,
}

impl FormResultStatus {
    /// Every status, in the order the docs list them.
    pub const ALL: [FormResultStatus; 5] = [
        FormResultStatus::Sent,
        FormResultStatus::Invalid,
        FormResultStatus::Closed,
        FormResultStatus::Limited,
        FormResultStatus::Refused,
    ];

    /// The status as the context names it (`"sent"`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            FormResultStatus::Sent => "sent",
            FormResultStatus::Invalid => "invalid",
            FormResultStatus::Closed => "closed",
            FormResultStatus::Limited => "limited",
            FormResultStatus::Refused => "refused",
        }
    }
}

/// A result page's content.
#[derive(Debug, Clone, PartialEq)]
pub struct FormResult {
    pub status: FormResultStatus,
    /// The message to show (plain text, as stored: the page curls it, like the form's title,
    /// when the site's typography setting does).
    pub message: String,
    /// On [`FormResultStatus::Invalid`], the form rendered again with the visitor's values and
    /// the errors (`ferropress_render::render_form` with key `"r"`); empty otherwise. It is
    /// written unescaped, so only rendered markup is accepted, never a plain string.
    pub form_html: Html,
    /// Where "back" goes: the posted `fp_from` path. One that isn't a path on this site
    /// ([`ferropress_core::forms::safe_from_path`]) is shown as `/`.
    pub back_url: String,
    /// The form's title.
    pub form_title: String,
}

/// `form_result` in the template context.
#[derive(Serialize)]
struct FormResultCtx<'a> {
    status: &'static str,
    message: String,
    form_html: &'a str,
    back_url: &'a str,
    form: FormCtx,
}

/// `form_result.form`.
#[derive(Serialize)]
struct FormCtx {
    title: String,
}

/// The context `form.html` is rendered with: the shared chrome fields every template reads,
/// the form's title as `title`, and `form_result`.
#[derive(Serialize)]
struct FormPageCtx<'a> {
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
    form_result: FormResultCtx<'a>,
}

impl<'a> FormResultCtx<'a> {
    /// `result` as a template reads it: its message and the form's title shown as `typography`
    /// says, from the live setting, as every page's title is.
    fn of(result: &'a FormResult, typography: Typography) -> Self {
        FormResultCtx {
            status: result.status.as_str(),
            message: typography.text(&result.message),
            // Only an invalid result shows the form again, whatever the caller passed.
            form_html: if result.status == FormResultStatus::Invalid {
                result.form_html.as_str()
            } else {
                ""
            },
            // Only a path on this site: anything else (another host, a `javascript:` URL)
            // goes back to the front page, whoever built the result.
            back_url: ferropress_core::forms::safe_from_path(&result.back_url).unwrap_or("/"),
            form: FormCtx {
                title: typography.text(&result.form_title),
            },
        }
    }
}

/// Render `result`'s page with the active theme, falling back to core's
/// [`form_result_fallback`] when the theme has no `form.html` or its render fails (logged).
/// Infallible by design: intake always has a page to send.
pub async fn render_form_result(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    result: &FormResult,
) -> String {
    match render_theme_form_result(theme, chrome, result).await {
        None => form_result_fallback(chrome.settings, result),
        Some(Ok(html)) => html,
        Some(Err(e)) => {
            tracing::error!(error = %e, "theme form.html failed to render; serving the core fallback");
            form_result_fallback(chrome.settings, result)
        }
    }
}

/// The theme's own result page: `None` when the theme ships no `form.html`, otherwise its
/// render, error included.
pub(crate) async fn render_theme_form_result(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    result: &FormResult,
) -> Option<Result<String, ThemeError>> {
    if !theme.has_template(FORM_RESULT_TEMPLATE) {
        return None;
    }
    let mut site = SiteCtx::from(chrome.settings);
    // A result page answers one visitor's post: never a page to index.
    site.noindex = true;
    let form_result = FormResultCtx::of(result, typography(chrome.settings));
    let ctx = FormPageCtx {
        page_title: page_title(&form_result.form.title, chrome.settings),
        page_description: None,
        canonical: None,
        site,
        is_home: false,
        preview_status: None,
        nav: chrome.menus.compose(chrome.index, chrome.taxonomies, None),
        features: chrome.features,
        widgets: chrome.widget_areas(),
        title: &form_result.form.title.clone(),
        form_result,
    };
    Some(theme.render_async(FORM_RESULT_TEMPLATE, &ctx).await)
}

/// A fully populated result-page context, serialized, for the context reference check
/// (`context_doc`): every field set, so every key path shows.
#[cfg(test)]
pub(super) fn doc_probe(
    site: SiteCtx<'_>,
    nav: BTreeMap<String, Vec<MenuItemCtx>>,
    widgets: &BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
) -> serde_json::Value {
    let result = FormResult {
        status: FormResultStatus::Invalid,
        message: "Check the fields marked.".to_owned(),
        form_html: Html("<form class=\"fp-form\"></form>".to_owned()),
        back_url: "/contact".to_owned(),
        form_title: "Contact".to_owned(),
    };
    serde_json::to_value(FormPageCtx {
        page_title: "Contact — Site".to_owned(),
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
        title: "Contact",
        form_result: FormResultCtx::of(&result, Typography::AsTyped),
    })
    .expect("serializes")
}

/// Core's result page, for a theme without a renderable `form.html`: the site title, the
/// form's title, the message, the form again on an invalid result (styled just enough to
/// use), and a link back. Every text is escaped; the form's HTML is the renderer's own.
pub(crate) fn form_result_fallback(settings: &SiteSettings, result: &FormResult) -> String {
    let ctx = FormResultCtx::of(result, typography(settings));
    let site = escape_html(settings.title_or_default());
    let title = escape_html(&ctx.form.title);
    let message = escape_html(&ctx.message);
    let back = escape_html(ctx.back_url);
    let form = ctx.form_html;
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>{title} — {site}</title>
<style>
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;
    background: #EEEFEA; color: #383B40; font: 16px/1.5 system-ui, sans-serif; }}
  main {{ width: min(32rem, 100%); box-sizing: border-box; padding: 2rem 1.5rem; }}
  .site {{ margin: 0 0 1.5rem; font-size: .8rem; letter-spacing: .2em; text-transform: uppercase; color: #6B6F76; }}
  h1 {{ margin: 0 0 .75rem; font: 700 2rem/1.15 Georgia, serif; color: #17191C; }}
  a {{ color: #9A2E11; }}
  .fp-field {{ margin: 0 0 1rem; border: 0; padding: 0; }}
  .fp-field__label {{ display: block; font-weight: 600; margin-bottom: .25rem; }}
  .fp-field__input {{ font: inherit; }}
  input.fp-field__input:not([type=checkbox]):not([type=radio]), select.fp-field__input,
  textarea.fp-field__input {{ display: block; width: 100%; box-sizing: border-box; padding: .5rem;
    border: 1px solid #B9BCB4; border-radius: 4px; background: #fff; }}
  .fp-field--checkbox .fp-field__label {{ display: inline; font-weight: 400; }}
  .fp-field__option {{ display: block; }}
  .fp-field__help {{ margin: .25rem 0 0; font-size: .875rem; color: #6B6F76; }}
  .fp-field__error {{ margin: .25rem 0 0; font-size: .875rem; color: #A1260D; }}
  [aria-invalid=true] {{ border-color: #A1260D; }}
  .fp-form__submit {{ font: inherit; padding: .5rem 1.25rem; border: 0; border-radius: 4px;
    background: #9A2E11; color: #fff; cursor: pointer; }}
</style>
</head>
<body>
<main>
<p class="site">{site}</p>
<h1>{title}</h1>
<p>{message}</p>
{form}
<p><a href="{back}">Go back</a></p>
</main>
</body>
</html>
"#
    )
}
