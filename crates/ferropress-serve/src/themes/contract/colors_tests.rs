//! [`Check::Colors`] on the example theme and on themes made to fail it.

use super::tests::{failing, minimal, minimal_with};
use super::*;
use crate::themes::ThemeRegistry;
use ferropress_render_form::DEFAULT_THEME;

#[test]
fn the_example_theme_draws_each_colour_it_declares() {
    let theme = minimal();
    let got: Vec<(&str, &str)> = theme
        .colors
        .iter()
        .map(|c| (c.name.as_str(), c.swatch.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("accent", "#1f4e5f"),
            ("muted", "#5d6b73"),
            ("rust", "#a1260d")
        ]
    );
    let report = check_only(&theme, &[Check::Colors]);
    assert!(report.passed(), "{report}");
}

#[test]
fn a_declared_colour_no_rule_names_fails_naming_it() {
    // `.fp-color-rusty` isn't the rule for `rust`.
    let theme = minimal_with("assets/css/site.css", ".fp-color-rust ", ".fp-color-rusty ");
    let findings = failing(&theme, Check::Colors);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].subject, "rust");
    assert!(
        findings[0]
            .message
            .contains("no stylesheet has a rule for .fp-color-rust;"),
        "{}",
        findings[0].message
    );
}

#[test]
fn a_theme_that_declares_no_colours_passes() {
    let theme = ThemeUnderCheck::from_registry(&ThemeRegistry::builtin(), DEFAULT_THEME)
        .expect("the built-in theme");
    assert!(theme.colors.is_empty());
    assert!(check_only(&theme, &[Check::Colors]).passed());
}
