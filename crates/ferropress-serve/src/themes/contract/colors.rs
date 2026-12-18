//! [`Check::Colors`]: every text colour a theme declares is drawn by its CSS.
//!
//! The editor's colour menu offers the colours the theme declares, and core renders a
//! chosen one as one class, `fp-color-<name>`; the colour it draws is the theme's CSS. As
//! with a font size ([`super::font_sizes`]), each needs a rule naming its class in the
//! theme's stylesheets or `<style>` elements, or it would be offered and change nothing. A
//! theme that declares no colours passes.

use super::checks::Findings;
use super::layout::{mentions, theme_css};
use super::{Check, Finding, ThemeUnderCheck};

pub(super) fn colors(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::Colors);
    if theme.colors.is_empty() {
        return f.into_vec();
    }
    let css = theme_css(theme);
    for color in &theme.colors {
        let class = format!(".fp-color-{}", color.name);
        if !mentions(&css, &class) {
            f.push(
                "stylesheets",
                &color.name,
                format!(
                    "theme.toml declares the colour {:?}, but no stylesheet has a rule for \
                     {class}; the editor would offer it and it would change nothing (add the \
                     rule, or remove the colour from [[colors]])",
                    color.name
                ),
                None,
            );
        }
    }
    f.into_vec()
}
