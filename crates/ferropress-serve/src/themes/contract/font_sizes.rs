//! [`Check::FontSizes`]: every font size a theme declares is drawn by its CSS.
//!
//! The editor's Size menu offers the sizes the theme declares, and core renders a chosen
//! one as one class, `fp-size-<name>`; how large it is is entirely the theme's CSS. As
//! with a block style ([`super::block_styles`]), each needs a rule naming its class in the
//! theme's stylesheets or `<style>` elements, or it would be offered and change nothing. A
//! theme that declares no sizes passes.

use super::checks::Findings;
use super::layout::{mentions, theme_css};
use super::{Check, Finding, ThemeUnderCheck};

pub(super) fn font_sizes(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::FontSizes);
    if theme.font_sizes.is_empty() {
        return f.into_vec();
    }
    let css = theme_css(theme);
    for size in &theme.font_sizes {
        let class = format!(".fp-size-{}", size.name);
        if !mentions(&css, &class) {
            f.push(
                "stylesheets",
                &size.name,
                format!(
                    "theme.toml declares the font size {:?}, but no stylesheet has a rule for \
                     {class}; the editor would offer it and it would change nothing (add the \
                     rule, or remove the size from [[font_sizes]])",
                    size.name
                ),
                None,
            );
        }
    }
    f.into_vec()
}
