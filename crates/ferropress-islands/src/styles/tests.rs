//! What the islands inject into a page must not restyle the page.
//!
//! The islands put two sheets into `<head>`: their own ([`ISLAND_CSS`]) and
//! rinch's theme sheet (`<style data-rinch-theme>`, which every rinch mount
//! injects, generated from [`island_theme`]). Both come after the host theme's
//! stylesheet, so any rule in them that can match the page's own elements
//! (`body`, `h1`, `a`, `*`, …) overrides the theme wherever specificity ties.
//! These tests read every selector of both sheets and require each one to be
//! scoped to markup the islands or rinch own.

use super::{ISLAND_CSS, island_theme};

/// Every selector in `css`: [`rules`]' selector lists, split.
fn selectors(css: &str) -> Vec<String> {
    rules(css)
        .into_iter()
        .flat_map(|(selectors, _)| selectors)
        .collect()
}

/// Every style rule in `css`, as its selectors and its declaration text. The
/// contents of `@keyframes` (`from`, `50%`) and of descriptor blocks
/// (`@font-face`) are not style rules and are skipped; a conditional group's
/// (`@media`, `@supports`, `@layer`) are rules and are read.
fn rules(css: &str) -> Vec<(Vec<String>, String)> {
    let mut text = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        let end = rest[start..].find("*/").expect("closed comment") + start + 2;
        rest = &rest[end..];
    }
    text.push_str(rest);

    // Per open block: whether its children are style rules, and, for a
    // style rule being read, the index of its entry in `out`.
    let mut blocks: Vec<(bool, Option<usize>)> = Vec::new();
    let mut out: Vec<(Vec<String>, String)> = Vec::new();
    let mut prelude = String::new();
    for ch in text.chars() {
        let reading = blocks.last().and_then(|&(_, rule)| rule);
        match ch {
            '{' => {
                let head = prelude.trim().to_owned();
                prelude.clear();
                let in_rules = blocks.last().is_none_or(|&(rules, _)| rules);
                if let Some(at) = head.strip_prefix('@') {
                    let name = at.split(|c: char| !c.is_alphanumeric() && c != '-').next();
                    let group = matches!(name, Some("media" | "supports" | "layer"));
                    blocks.push((in_rules && group, None));
                } else if in_rules {
                    let selectors = head.split(',').map(|s| s.trim().to_owned()).collect();
                    out.push((selectors, String::new()));
                    // A style rule's body is declarations, not rules.
                    blocks.push((false, Some(out.len() - 1)));
                } else {
                    blocks.push((false, None));
                }
            }
            '}' => {
                blocks.pop();
                prelude.clear();
            }
            ';' => prelude.clear(),
            _ => prelude.push(ch),
        }
        if let Some(i) = reading
            && ch != '}'
        {
            out[i].1.push(ch);
        }
    }
    out
}

/// The property names declared in a rule's declaration text.
fn properties(declarations: &str) -> Vec<String> {
    declarations
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(name, _)| name.trim().to_owned())
        .collect()
}

/// Whether `selector` can match only inside markup carrying one of the
/// `owners` class/attribute prefixes. What follows the last sibling
/// combinator must name an owner on its subject or an ancestor:
/// `.fp-a + p` matches a page's `p` beside an island, `.fp-a p` does not.
fn owned_by(selector: &str, owners: &[&str]) -> bool {
    let after_siblings = selector.rsplit(['+', '~']).next().unwrap_or(selector);
    owners.iter().any(|o| after_siblings.contains(o))
}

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
    let all = rules(&css);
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

/// The test's own reader: a rule outside an owner is found, keyframe stops are
/// not taken for selectors, and comments are skipped.
#[test]
fn selector_reader_finds_unscoped_rules_and_skips_keyframes() {
    let css = "/* c { } */ :root { --a: 1; } @media (x) { body, .fp-a h1 { m: 0 } } \
               @keyframes k { from { o: 0 } 50% { o: 1 } } .fp-b + p { c: red }";
    assert_eq!(selectors(css), [":root", "body", ".fp-a h1", ".fp-b + p"]);
    let unscoped: Vec<_> = selectors(css)
        .into_iter()
        .filter(|s| !owned_by(s, &[".fp-"]))
        .collect();
    assert_eq!(unscoped, [":root", "body", ".fp-b + p"]);
    let root = &rules(css)[0];
    assert_eq!(root.0, [":root"]);
    assert_eq!(properties(&root.1), ["--a"]);
    let both = rules(":root { --a: url(x); color-scheme: dark }");
    assert_eq!(properties(&both[0].1), ["--a", "color-scheme"]);
}
