//! The code editor's colours in the theme screens, light and dark, from the
//! mockups' tokens (`docs/design/mockups/theme-editing/theme-editing.css`,
//! `--code-*` and `--syn-*`; the find widget's from `find-replace.html`),
//! and the signal that follows the admin's colour scheme so the editor
//! switches with the page.
//!
//! The page's own colours are CSS tokens keyed on the scheme; rinch-ce's token
//! colours are a Rust [`EditorTheme`], so the scheme's `dark` memo drives a
//! signal the editor reads.

use super::super::scheme::SchemeCtx;
use rinch::prelude::*;
use rinch_code_editor::{Chrome, EditorTheme, Rgba};
use rinch_code_editor_model::{Style, Theme};

/// The colours for one scheme, as `#rrggbb` (`#rrggbbaa` for the translucent
/// match highlights, drawn over the selection).
struct Palette {
    background: &'static str,
    foreground: &'static str,
    gutter: &'static str,
    line_number: &'static str,
    current_line: &'static str,
    selection: &'static str,
    caret: &'static str,
    tag: &'static str,
    attr: &'static str,
    string: &'static str,
    jinja: &'static str,
    keyword: &'static str,
    property: &'static str,
    number: &'static str,
    comment: &'static str,
    punct: &'static str,
    /// The find widget: every match and the current one, translucent ochre
    /// (the dark scheme's `--ochre`, in both schemes, as in the mockup), the
    /// current one outlined in minium.
    find_match: &'static str,
    find_current: &'static str,
    find_outline: &'static str,
    /// The widget itself, a raised sheet of paper (`--paper-raise`, `--ink-2`,
    /// `--rule-strong`), its fields on the code background.
    widget: &'static str,
    widget_text: &'static str,
    widget_rule: &'static str,
    field: &'static str,
    /// A toggle that is on (`--blue-wash`, outlined in `--blue`), and the
    /// invalid-regex colour (`--minium`).
    toggle_on: &'static str,
    toggle_on_rule: &'static str,
    error: &'static str,
}

const LIGHT: Palette = Palette {
    background: "#F8F8F4",
    foreground: "#1B1E22",
    gutter: "#EFEFEA",
    line_number: "#A3A69E",
    current_line: "#ECEDE6",
    selection: "#DCE3EA",
    caret: "#1B1E22",
    tag: "#9A2E11",
    attr: "#8A6412",
    string: "#2E6A4E",
    jinja: "#2F5E8C",
    keyword: "#6D3F8C",
    property: "#2F5E8C",
    number: "#9A2E11",
    comment: "#8C9088",
    punct: "#6B6F76",
    find_match: "#D4A84E59",
    find_current: "#D4A84EB3",
    find_outline: "#C23A18",
    widget: "#F5F6F1",
    widget_text: "#383B40",
    widget_rule: "#C6C7C0",
    field: "#F8F8F4",
    toggle_on: "#E3EAF1",
    toggle_on_rule: "#2F5E8C",
    error: "#C23A18",
};

const DARK: Palette = Palette {
    background: "#131518",
    foreground: "#E6E7E3",
    gutter: "#181B1F",
    line_number: "#4F545B",
    current_line: "#1C2025",
    selection: "#24384D",
    caret: "#E6E7E3",
    tag: "#F08A68",
    attr: "#D4A84E",
    string: "#8CC7A6",
    jinja: "#8FB8E2",
    keyword: "#C59AE0",
    property: "#8FB8E2",
    number: "#F08A68",
    comment: "#6A7078",
    punct: "#8E939A",
    find_match: "#D4A84E40",
    find_current: "#D4A84E80",
    find_outline: "#D9502A",
    widget: "#1E2125",
    widget_text: "#C9CCD0",
    widget_rule: "#3A3F45",
    field: "#131518",
    toggle_on: "#1B2633",
    toggle_on_rule: "#7FAAD6",
    error: "#D9502A",
};

fn hex(s: &str) -> Rgba {
    Rgba::from_hex(s).unwrap_or_else(|| panic!("palette colour {s} is not #rrggbb[aa]"))
}

/// The token rules: each highlight scope a theme's grammars name (Jinja with
/// its injected HTML, CSS, JavaScript, JSON, TOML), mapped onto the mockups'
/// nine syntax colours. Jinja's `{{ }}` and `{% %}` are `keyword.directive`.
fn tokens(p: &Palette) -> Theme {
    let rules: &[(&str, &str)] = &[
        ("keyword", p.keyword),
        ("keyword.directive", p.jinja),
        ("conditional", p.keyword),
        ("repeat", p.keyword),
        ("tag", p.tag),
        ("attribute", p.attr),
        ("string", p.string),
        ("character", p.string),
        ("number", p.number),
        ("float", p.number),
        ("boolean", p.number),
        ("constant", p.number),
        ("comment", p.comment),
        ("punctuation", p.punct),
        ("operator", p.punct),
        ("property", p.property),
        ("field", p.property),
        ("function", p.jinja),
        ("type", p.tag),
        ("variable.builtin", p.keyword),
        ("constant.builtin", p.keyword),
    ];
    rules
        .iter()
        .fold(
            Theme::builder().default_foreground(hex(p.foreground)),
            |builder, (scope, color)| builder.rule(*scope, Style::fg(hex(color))),
        )
        .build()
}

fn editor_theme(p: &Palette) -> EditorTheme {
    EditorTheme {
        tokens: tokens(p),
        chrome: Chrome {
            background: hex(p.background),
            foreground: hex(p.foreground),
            gutter_background: hex(p.gutter),
            line_number: hex(p.line_number),
            current_line: hex(p.current_line),
            selection: hex(p.selection),
            caret: hex(p.caret),
            overflow_background: hex(p.jinja),
            overflow_foreground: hex(p.background),
            find_match: hex(p.find_match),
            find_match_current: hex(p.find_current),
            find_match_border: hex(p.find_outline),
            widget_background: hex(p.widget),
            widget_foreground: hex(p.widget_text),
            widget_border: hex(p.widget_rule),
            input_background: hex(p.field),
            toggle_active: hex(p.toggle_on),
            toggle_active_border: hex(p.toggle_on_rule),
            error: hex(p.error),
        },
    }
}

/// The editor's colours for the light or the dark scheme.
pub(crate) fn theme_for(dark: bool) -> EditorTheme {
    editor_theme(if dark { &DARK } else { &LIGHT })
}

/// A signal holding the editor theme for the admin's colour scheme now, kept
/// following it (the viewer's light/dark toggle, or the system's setting): the
/// editor repaints with no remount. Made once per screen bundle, at sign-in.
pub(crate) fn follow_scheme(scheme: SchemeCtx) -> Signal<EditorTheme> {
    let theme = Signal::new(theme_for(scheme.dark.get()));
    scheme.follow(move |dark| theme.set(theme_for(dark)));
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_palettes_parse_and_jinja_delimiters_get_the_jinja_colour() {
        for dark in [false, true] {
            let theme = theme_for(dark);
            let p = if dark { &DARK } else { &LIGHT };
            let jinja = theme.tokens.resolve("keyword.directive");
            let keyword = theme.tokens.resolve("keyword.conditional");
            assert_eq!(theme.tokens.color(jinja.foreground()), Some(hex(p.jinja)));
            assert_eq!(
                theme.tokens.color(keyword.foreground()),
                Some(hex(p.keyword))
            );
            assert_eq!(theme.chrome.background, hex(p.background));
        }
    }

    /// Find's match rectangles are drawn over the selection and under the
    /// text: an opaque one would hide a selected match, so both are translucent,
    /// the current match the stronger of the two.
    #[test]
    fn find_highlights_are_translucent_and_the_current_one_stronger() {
        for dark in [false, true] {
            let chrome = theme_for(dark).chrome;
            let (all, current) = (chrome.find_match.a, chrome.find_match_current.a);
            assert!(all < 0xFF && current < 0xFF, "dark={dark}");
            assert!(current > all, "dark={dark}");
        }
    }
}
