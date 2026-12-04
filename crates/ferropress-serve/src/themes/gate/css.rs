//! Step 8, first half: stylesheet `url(…)` references to theme-relative files that the draft
//! does not ship. A relative `url()` in `assets/css/site.css` resolves against
//! `assets/css/`, as a browser resolves it against the stylesheet's own URL; a missing target
//! is a broken background, font or cursor, not a broken page, so it only warns.

use std::borrow::Cow;

use super::report::Issue;
use crate::themes::assets::ASSETS_DIR;
use crate::themes::files::ThemeFiles;
use crate::themes::load::line_at;

/// One warning per `url(…)` in a `.css` asset that names a theme-relative file the tree does
/// not hold, or that climbs out of `assets/`.
pub(super) fn css_url_warnings(files: &ThemeFiles) -> Vec<Issue> {
    let mut issues = Vec::new();
    for path in files.paths() {
        let Some(rel) = path
            .strip_prefix(ASSETS_DIR)
            .and_then(|p| p.strip_prefix('/'))
        else {
            continue;
        };
        if !rel.to_ascii_lowercase().ends_with(".css") {
            continue;
        }
        let text = String::from_utf8_lossy(files.get(path).unwrap_or_default());
        let dir = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
        for (offset, target) in url_references(&text) {
            let Some(relative) = theme_relative(&target) else {
                continue;
            };
            let line = Some(line_at(&text, offset));
            match resolve(dir, &relative) {
                Some(resolved) if files.get(&format!("{ASSETS_DIR}/{resolved}")).is_some() => {}
                Some(resolved) => issues.push(
                    Issue::warning(
                        "css-url",
                        format!(
                            "url({target}) names {ASSETS_DIR}/{resolved}, which the theme does \
                             not ship"
                        ),
                    )
                    .in_file(path, line),
                ),
                None => issues.push(
                    Issue::warning(
                        "css-url",
                        format!(
                            "url({target}) climbs out of the theme's {ASSETS_DIR}/ folder, so \
                             it names no theme file"
                        ),
                    )
                    .in_file(path, line),
                ),
            }
        }
    }
    issues
}

/// Every `url(…)` argument in `css` outside comments, unquoted and trimmed, with the byte
/// offset of its `url(`.
pub(super) fn url_references(css: &str) -> Vec<(usize, String)> {
    let css = blank_comments(css);
    let lower = css.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = lower[from..].find("url(") {
        let at = from + found;
        from = at + "url(".len();
        // `url(` inside an identifier (`myurl(`) is not a url token.
        let starts_token = css[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_'));
        if !starts_token {
            continue;
        }
        let rest = css[from..].trim_start();
        let argument = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => rest[1..].find(quote).map(|end| &rest[1..1 + end]),
            Some(_) => rest.find(')').map(|end| rest[..end].trim_end()),
            None => None,
        };
        if let Some(argument) = argument {
            out.push((at, argument.trim().to_owned()));
        }
    }
    out
}

/// `css` with each `/* … */` comment replaced by spaces (newlines kept), so offsets and line
/// numbers still match the original text.
fn blank_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let (comment, after) = match rest[start + 2..].find("*/") {
            Some(end) => rest[start..].split_at(end + 4),
            None => (&rest[start..], ""),
        };
        out.extend(comment.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The path part of a theme-relative reference (no scheme, not root-relative, not a fragment
/// or `data:`), without its query and fragment and percent-decoded; `None` for anything else.
fn theme_relative(target: &str) -> Option<String> {
    if target.is_empty() || target.starts_with('#') || target.starts_with('/') {
        return None;
    }
    let before_path = target.split(['/', '?', '#']).next().unwrap_or(target);
    if before_path.contains(':') {
        return None; // a scheme: `data:`, `https:`, `blob:` …
    }
    let path = target.split(['?', '#']).next().unwrap_or(target);
    if path.is_empty() {
        return None;
    }
    let decoded: Cow<'_, str> = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    Some(decoded.into_owned())
}

/// `relative` resolved against the stylesheet's folder `dir` (both relative to `assets/`);
/// `None` when it climbs above `assets/`.
fn resolve(dir: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}
