//! The code editor's colours in the theme screens, light and dark, from the
//! mockups' tokens (`docs/design/mockups/theme-editing/theme-editing.css`,
//! `--code-*` and `--syn-*`), and the signal that follows the system's colour
//! scheme so the editor switches with the page.
//!
//! The page's own colours follow `prefers-color-scheme` in CSS; rinch-ce's token
//! colours are a Rust [`EditorTheme`], so the same media query drives a signal
//! the editor reads.

use rinch::prelude::*;
use rinch_code_editor::{Chrome, EditorTheme, Rgba};
use rinch_code_editor_model::{Style, Theme};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// The colours for one scheme, as `#rrggbb`.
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
};

fn hex(s: &str) -> Rgba {
    Rgba::from_hex(s).unwrap_or_else(|| panic!("palette colour {s} is not #rrggbb"))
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
        },
    }
}

/// The editor's colours for the light or the dark scheme.
pub(crate) fn theme_for(dark: bool) -> EditorTheme {
    editor_theme(if dark { &DARK } else { &LIGHT })
}

const DARK_QUERY: &str = "(prefers-color-scheme: dark)";

/// A signal holding the editor theme for the system's colour scheme now, kept
/// following it: the `change` listener writes the signal, and the editor
/// repaints with no remount. The listener lives as long as the page (one per
/// screen bundle, made once at sign-in).
pub(crate) fn follow_system_scheme() -> Signal<EditorTheme> {
    let query = web_sys::window().and_then(|w| w.match_media(DARK_QUERY).ok().flatten());
    let dark = query.as_ref().is_some_and(|q| q.matches());
    let theme = Signal::new(theme_for(dark));
    if let Some(query) = query {
        let on_change = Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(
            move |event: web_sys::MediaQueryListEvent| theme.set(theme_for(event.matches())),
        );
        // A listener that cannot be added leaves the editor on the scheme it
        // started with; the page's CSS still follows.
        let _ =
            query.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
        on_change.forget();
    }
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
}
