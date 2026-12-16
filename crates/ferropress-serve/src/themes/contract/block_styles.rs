//! [`Check::BlockStyles`]: every block style a theme declares is drawn by its CSS.
//!
//! The editor offers a block the styles its theme declares, and core renders a chosen one
//! as one class, `fp-style-<name>`; the look is entirely the theme's CSS. A declared style
//! no rule names would be offered and do nothing, so each needs a rule naming its class in
//! the theme's stylesheets or `<style>` elements (comments aside). Whether the rule looks
//! right is the theme's business. A theme that declares no styles passes.

use super::checks::Findings;
use super::layout::{mentions, theme_css};
use super::{Check, Finding, ThemeUnderCheck};

pub(super) fn block_styles(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::BlockStyles);
    if theme.block_styles.is_empty() {
        return f.into_vec();
    }
    let css = theme_css(theme);
    for style in &theme.block_styles {
        let class = format!(".fp-style-{}", style.name);
        if !mentions(&css, &class) {
            f.push(
                "stylesheets",
                &style.name,
                format!(
                    "theme.toml declares the block style {:?}, but no stylesheet has a rule for \
                     {class}; the editor would offer it and it would change nothing (add the \
                     rule, or remove the style from [block_styles])",
                    style.name
                ),
                None,
            );
        }
    }
    f.into_vec()
}
