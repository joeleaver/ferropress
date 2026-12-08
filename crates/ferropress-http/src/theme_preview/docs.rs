//! The documents the preview frame shows when there is no page of the previewed tree to
//! show: core's own, never the theme's, since the theme may be what failed. Each fits the
//! frame (no link out: a link would leave the preview for the public site) and names what
//! to do next. Every interpolated string is HTML-escaped.

use ferropress_serve::content::escape_html;
use ferropress_serve::themes::gate::{Issue, Severity};

/// The page for a path the previewed tree failed to render, listing why.
pub(super) fn failed(path: &str, problems: &[Issue]) -> String {
    let items: String = problems
        .iter()
        .map(|p| {
            let at = match (&p.path, p.line) {
                (Some(file), Some(line)) => format!("{file}:{line}"),
                (Some(file), None) => file.clone(),
                _ => String::new(),
            };
            let kind = match p.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            };
            format!(
                "<li class=\"{kind}\"><code>{}</code> {}</li>",
                escape_html(&at),
                escape_html(&p.message)
            )
        })
        .collect();
    document(
        "This page does not render",
        &format!(
            "<p>The previewed theme failed to render <code>{}</code>. Fix it in the editor, \
             save, and reload this preview.</p><ul>{items}</ul>",
            escape_html(path)
        ),
    )
}

/// The page for a token whose draft or revision is gone.
pub(super) fn gone(why: &str) -> String {
    document(
        "Nothing to preview",
        &format!("<p>{}</p>", escape_html(why)),
    )
}

/// The page for a token that grants nothing.
pub(super) fn not_granted() -> String {
    document(
        "This preview has expired",
        "<p>Preview links last 15 minutes and end when you sign out. Open the preview again \
         from the theme editor or its history.</p>",
    )
}

/// The page for an asset the previewed tree does not ship.
pub(super) fn no_such_asset(path: &str) -> String {
    document(
        "No such asset",
        &format!(
            "<p>The previewed theme has no <code>assets/{}</code>.</p>",
            escape_html(path)
        ),
    )
}

/// The page for a fault on the server's side (logged).
pub(super) fn fault() -> String {
    document(
        "The preview failed",
        "<p>Something went wrong on the server while rendering this preview. Reload to try \
         again.</p>",
    )
}

/// A minimal status document with `heading` and the trusted markup `body`.
fn document(heading: &str, body: &str) -> String {
    let heading = escape_html(heading);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>{heading}</title>
<style>
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;
    background: #EEEFEA; color: #383B40; font: 16px/1.5 system-ui, sans-serif; }}
  main {{ max-width: 40rem; padding: 2rem 1.5rem; }}
  h1 {{ margin: 0 0 .75rem; font: 700 1.6rem/1.2 Georgia, serif; color: #17191C; }}
  ul {{ padding-left: 1.2rem; }}
  li {{ margin: .4rem 0; }}
  li.error code {{ color: #9A2E11; }}
  code {{ font: .85rem/1.4 ui-monospace, monospace; }}
  @media (prefers-color-scheme: dark) {{
    body {{ background: #17191C; color: #C9CCD1; }}
    h1 {{ color: #F2F2EE; }}
    li.error code {{ color: #F08A6C; }}
  }}
</style>
</head>
<body>
<main>
<h1>{heading}</h1>
{body}
</main>
</body>
</html>
"#
    )
}
