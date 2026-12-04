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

/// Every style rule's selector list in `css`, split into its selectors. The
/// contents of `@keyframes` (`from`, `50%`) and of descriptor blocks
/// (`@font-face`) are not selectors and are skipped; a conditional group's
/// (`@media`, `@supports`, `@layer`) are rules and are read.
fn selectors(css: &str) -> Vec<String> {
    let mut text = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        let end = rest[start..].find("*/").expect("closed comment") + start + 2;
        rest = &rest[end..];
    }
    text.push_str(rest);

    // Per open block: whether its children are style rules.
    let mut rule_blocks: Vec<bool> = Vec::new();
    let mut out = Vec::new();
    let mut prelude = String::new();
    for ch in text.chars() {
        match ch {
            '{' => {
                let head = prelude.trim().to_owned();
                prelude.clear();
                let in_rules = rule_blocks.last().copied().unwrap_or(true);
                if let Some(at) = head.strip_prefix('@') {
                    let name = at.split(|c: char| !c.is_alphanumeric() && c != '-').next();
                    let group = matches!(name, Some("media" | "supports" | "layer"));
                    rule_blocks.push(in_rules && group);
                } else {
                    if in_rules {
                        out.extend(head.split(',').map(|s| s.trim().to_owned()));
                    }
                    // A style rule's body is declarations, not rules.
                    rule_blocks.push(false);
                }
            }
            '}' => {
                rule_blocks.pop();
                prelude.clear();
            }
            ';' => prelude.clear(),
            _ => prelude.push(ch),
        }
    }
    out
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

/// The rinch theme sheet the islands' mounts inject holds nothing that
/// matches the host page: only the `:root` custom properties and rules scoped
/// to rinch's own classes. Its base styles (`html`, `body`, `h1`–`h6`, `a`,
/// `code`, `*`, the focus rules and the reduced-motion rule) restyled every
/// page with a comments island on it.
#[test]
fn rinch_theme_sheet_matches_nothing_on_the_host_page() {
    let css = rinch::generate_theme_css_string(&island_theme());
    let unscoped: Vec<_> = selectors(&css)
        .into_iter()
        .filter(|s| s != ":root" && !owned_by(s, &[".rinch-", "[data-rinch"]))
        .collect();
    assert!(
        unscoped.is_empty(),
        "rinch theme rules that restyle the host page: {unscoped:?}"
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
}
