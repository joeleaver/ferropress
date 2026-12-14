//! What the islands inject into a page must not restyle the page.
//!
//! The islands put two sheets into `<head>`: their own ([`ISLAND_CSS`]) and
//! rinch's theme sheet (`<style data-rinch-theme>`, which every rinch mount
//! injects, generated from [`island_theme`]). Both come after the host theme's
//! stylesheet, so any rule in them that can match the page's own elements
//! (`body`, `h1`, `a`, `*`, …) overrides the theme wherever specificity ties.
//! These tests read every selector of both sheets and require each one to be
//! scoped to markup the islands or rinch own.
//!
//! rinch-web also injects `<style data-rinch-editor-web>` once per page, a
//! single rule scoped to `[data-pm-editor]` (rinch's editor, which no island
//! mounts). Its CSS is a private constant of rinch-web, so these tests can't
//! read it; the browser check in the PR reads it from the page instead.

mod colour;
mod contrast;
mod narrow;
mod reader;

use super::{ISLAND_CSS, island_theme};
use reader::{owned_by, properties, rules, selectors};

/// The islands' own sheet styles only `.fp-*` markup.
#[test]
fn island_sheet_styles_only_island_markup() {
    let all = selectors(ISLAND_CSS);
    assert!(all.len() > 20, "the reader found the rules: {all:?}");
    let unscoped: Vec<_> = all.iter().filter(|s| !owned_by(s, &[".fp-"])).collect();
    assert!(
        unscoped.is_empty(),
        "island rules that can match the host page: {unscoped:?}"
    );
}

/// The islands' colours come from the host theme (`--fp-*`, else the
/// inherited text colour), never from rinch's palette: rinch defines it on
/// `:root` as a fixed light (or dark) scheme, so on a dark host theme a
/// `var(--rinch-color-text)` is dark text on a dark page.
#[test]
fn island_sheet_takes_no_colour_from_rinch() {
    assert!(
        !ISLAND_CSS.contains("--rinch-"),
        "the island sheet reads rinch's palette"
    );
}

/// What marks markup as rinch's own: its `rinch-*` classes (as a class
/// selector, or the attribute selectors `BaseStyles::Off` uses to give them
/// the theme's `color-scheme`) and its `data-rinch*` attributes. No host page
/// uses them.
const RINCH_OWNED: &[&str] = &[
    ".rinch-",
    "[class^=\"rinch-\"]",
    "[class*=\" rinch-\"]",
    "[data-rinch",
];

/// The rinch theme sheet the islands' mounts inject holds nothing that
/// matches the host page: only rules scoped to rinch's own classes, and on
/// `:root` only custom properties. Its base styles (`html`, `body`, `h1`–`h6`,
/// `a`, `code`, `*`, the focus rules and the reduced-motion rule) restyled
/// every page with a comments island on it, and a `color-scheme` on `:root`
/// turns a dark page's form controls and scrollbars light.
#[test]
fn rinch_theme_sheet_matches_nothing_on_the_host_page() {
    let css = rinch::generate_theme_css_string(&island_theme());
    let all = rules(&css).expect("the theme sheet reads");
    assert!(
        all.iter().any(|(s, _)| s == &[":root"]),
        "the reader found the theme sheet's rules: {all:?}"
    );
    let unscoped: Vec<_> = selectors(&css)
        .into_iter()
        .filter(|s| s != ":root" && !owned_by(s, RINCH_OWNED))
        .collect();
    assert!(
        unscoped.is_empty(),
        "rinch theme rules that restyle the host page: {unscoped:?}"
    );
    let on_root: Vec<_> = all
        .iter()
        .filter(|(s, _)| s.iter().any(|s| s == ":root"))
        .flat_map(|(_, body)| properties(body))
        .filter(|p| !p.starts_with("--"))
        .collect();
    assert!(
        on_root.is_empty(),
        "rinch theme properties declared on the host page's root: {on_root:?}"
    );
    assert!(
        !css.contains("prefers-reduced-motion"),
        "the reduced-motion rule overrides every animation on the host page"
    );
}
