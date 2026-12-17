//! How the islands are styled, and what they leave alone.
//!
//! An island is a guest in a page its theme styled, so two rules hold:
//!
//! * **Nothing an island injects matches the host page.** The islands' own
//!   sheet ([`ISLAND_CSS`]) styles only their `.fp-*` markup. rinch's theme
//!   sheet, which every rinch mount injects into `<head>`, is configured by
//!   [`island_theme`] to carry no base styles and no component sheet; see
//!   that function for what it still carries.
//! * **The host theme drives the islands' look.** The islands inherit the
//!   page's font and text colour, and derive their muted text, borders and
//!   tints from that colour. A theme sets the `--fp-*` custom properties
//!   listed in `docs/islands.md` to restyle them; rinch's `--rinch-*`
//!   palette (a fixed light or dark scheme that knows nothing of the host) is
//!   not used.

use rinch_core::element::{BaseStyles, ComponentStyles, ThemeProviderProps};

/// The rinch theme every island mounts with.
///
/// With it, the `<style data-rinch-theme>` sheet each mount injects carries
/// exactly:
///
/// * a `:root` block declaring only the `--rinch-*` custom properties, which
///   no island rule reads;
/// * a `color-scheme` rule on elements with a `rinch-*` class
///   (`[class^="rinch-"], [class*=" rinch-"]`);
/// * rinch's window-chrome rules (`.rinch-context-menu*`,
///   `.rinch-borderlesswindow*`, `.rinch-app-menu*`), which rinch keeps even
///   with the component sheet off, and which match only that chrome's markup.
///
/// [`BaseStyles::Off`] leaves out the base styles (the `box-sizing` reset;
/// the `html`, `body`, heading, link, code and form-control rules; the focus
/// rules; the reduced-motion rule) and the `color-scheme` on `:root`, all of
/// which would restyle the host page. [`ComponentStyles::Off`] leaves out the
/// component sheet (about 1,300 `.rinch-*` rules): the islands are raw
/// elements with their own classes.
pub fn island_theme() -> ThemeProviderProps {
    ThemeProviderProps {
        base_styles: BaseStyles::Off,
        component_styles: ComponentStyles::Off,
        ..Default::default()
    }
}

/// Inject the island stylesheet into `<head>` exactly once per page (guarded
/// by element id).
pub fn inject_island_styles() {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if doc.get_element_by_id(STYLE_ID).is_some() {
        return;
    }
    let Ok(style) = doc.create_element("style") else {
        return;
    };
    let _ = style.set_attribute("id", STYLE_ID);
    style.set_text_content(Some(ISLAND_CSS));
    if let Some(head) = doc.head() {
        let _ = head.append_child(&style);
    }
}

const STYLE_ID: &str = "fp-islands-style";

/// The islands' stylesheet. Ported from the HTML-first mockup
/// (`design/mockup.html`). Every rule is scoped to an `.fp-*` class, and every
/// colour is a theme's `--fp-*` property or, by default, derived from the
/// text colour the island inherits, so it reads on light and dark themes
/// alike. Links are left to the host theme's own `a` rules.
///
/// It also fits any content column the theme gives it, down to a phone's
/// (issue #210), so a post never scrolls sideways because of an island.
/// Every grid declares its columns with a zero minimum (`minmax(0, 1fr)`; a
/// bare `1fr` or an implicit column has an `auto` minimum, which is its
/// content's width), and the name and email row puts its fields side by side
/// only while each gets at least 12rem. Every flex row may wrap (the comment
/// head's date drops below a long name; the search input shrinks first, so
/// its button moves down only in a column narrower than the button). The
/// form controls fill their track and may shrink below their intrinsic
/// width (an `<input>`'s is about 20 characters), and text wraps anywhere a
/// long word or link would otherwise stick out. `styles/tests/narrow.rs`
/// checks each of these; it can't lay a page out, so a new rule that sets a
/// fixed width needs the same care.
pub const ISLAND_CSS: &str = r#"
.fp-island {
  color: var(--fp-fg, currentColor);
  font-size: 0.95rem;
  line-height: 1.55;
  overflow-wrap: anywhere;
}
.fp-h2 { font-size: 1.05rem; font-weight: 650; letter-spacing: -0.01em; margin: 0 0 16px; }
.fp-count { color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent)); font-weight: 400; font-size: 0.85rem; margin-left: 6px; }
.fp-state { color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent)); padding: 8px 0; }
.fp-state.err { color: var(--fp-danger, color-mix(in srgb, #d1453b 75%, currentColor)); }
.fp-thread { display: grid; grid-template-columns: minmax(0, 1fr); gap: 16px; }
.fp-comment { display: grid; grid-template-columns: minmax(0, 1fr); gap: 4px; }
.fp-reply { margin-left: 6px; padding-left: 16px; border-left: 2px solid var(--fp-border, color-mix(in srgb, currentColor 20%, transparent)); }
.fp-comment-head { display: flex; flex-wrap: wrap; align-items: baseline; gap: 0 8px; }
.fp-author { font-weight: 600; }
.fp-time { color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent)); font-size: 0.8rem; }
.fp-body { margin: 0; white-space: pre-wrap; }
.fp-form { margin-top: 28px; padding-top: 24px; border-top: 1px solid var(--fp-border, color-mix(in srgb, currentColor 20%, transparent)); display: grid; grid-template-columns: minmax(0, 1fr); gap: 10px; }
.fp-form-title { font-weight: 600; }
.fp-closed { margin: 28px 0 0; padding-top: 16px; border-top: 1px solid var(--fp-border, color-mix(in srgb, currentColor 20%, transparent)); color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent)); }
.fp-row { display: grid; gap: 10px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr)); }
.fp-field { display: grid; grid-template-columns: minmax(0, 1fr); gap: 4px; }
.fp-field label { font-size: 0.8rem; color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent)); }
.fp-input, .fp-textarea {
  font: inherit; color: inherit; background: var(--fp-surface, transparent);
  border: 1px solid var(--fp-border, color-mix(in srgb, currentColor 28%, transparent));
  border-radius: var(--fp-radius, 8px); padding: 8px 10px;
  width: 100%; min-width: 0; box-sizing: border-box;
}
/* Placeholders in the muted colour. Without this rule browsers apply their
   own, which miss AA on a light page: Chromium's #757575, and Firefox's
   inherited colour at opacity 0.54, which `opacity: 1` undoes. */
.fp-input::placeholder, .fp-textarea::placeholder {
  color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent));
  opacity: 1;
}
.fp-input:focus, .fp-textarea:focus { outline: 2px solid var(--fp-accent, currentColor); outline-offset: 1px; }
.fp-textarea { min-height: 84px; resize: vertical; }
.fp-btn {
  justify-self: start; font: inherit; font-weight: 550; cursor: pointer;
  /* For a theme that sets --fp-accent but not --fp-on-accent: white on an
     accent darker than luminance 0.17913, black on one at or above it, the
     pick that is at least 4.58:1 for every opaque accent (black and white
     tie there). The hover fill moves the accent 15% the other way, and the
     hovered label is picked the same way against the hover fill actually
     painted: the theme's --fp-accent-hover if set, else that moved accent.
     With neither colour set these are invalid at computed-value time, so
     unset, and the fallbacks below apply. */
  --fp-btn-auto-label: color(from var(--fp-accent) xyz-d65
    clamp(0, (0.17913 - y) * infinity, 0.950456)
    clamp(0, (0.17913 - y) * infinity, 1)
    clamp(0, (0.17913 - y) * infinity, 1.089058) / 1);
  --fp-btn-auto-hover: color-mix(in srgb, var(--fp-accent) 85%, color(from var(--fp-accent) xyz-d65
    clamp(0, (y - 0.17913) * infinity, 0.950456)
    clamp(0, (y - 0.17913) * infinity, 1)
    clamp(0, (y - 0.17913) * infinity, 1.089058) / 1));
  --fp-btn-auto-hover-label: color(from var(--fp-accent-hover, var(--fp-btn-auto-hover)) xyz-d65
    clamp(0, (0.17913 - y) * infinity, 0.950456)
    clamp(0, (0.17913 - y) * infinity, 1)
    clamp(0, (0.17913 - y) * infinity, 1.089058) / 1);
  background: var(--fp-accent, transparent);
  color: var(--fp-on-accent, var(--fp-btn-auto-label, inherit));
  border: 1px solid var(--fp-accent, currentColor); border-radius: var(--fp-radius, 8px); padding: 8px 16px;
}
/* Hover, with no accent (the label then stays the text colour): a light tint
   of the text colour, never a fill the label can't be read on. */
.fp-btn:hover {
  background: var(--fp-accent-hover, var(--fp-btn-auto-hover, color-mix(in srgb, currentColor 8.5%, transparent)));
  color: var(--fp-on-accent-hover, var(--fp-on-accent, var(--fp-btn-auto-hover-label, inherit)));
}
.fp-btn[disabled] { opacity: 0.6; cursor: default; }
.fp-confirm { margin-top: 28px; padding: 14px 16px; border-radius: var(--fp-radius, 8px); background: var(--fp-surface-2, color-mix(in srgb, currentColor 6%, transparent)); border: 1px solid var(--fp-border, color-mix(in srgb, currentColor 20%, transparent)); }
.fp-confirm strong { display: block; }
.fp-search-bar { display: flex; flex-wrap: wrap; gap: 8px; }
.fp-search-bar .fp-input { flex: 1; }
.fp-results { margin: 16px 0 0; padding: 0; list-style: none; display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; }
.fp-result { display: grid; grid-template-columns: minmax(0, 1fr); gap: 2px; }
.fp-result a { font-weight: 600; }
.fp-excerpt { color: var(--fp-muted, color-mix(in srgb, currentColor 75%, transparent)); font-size: 0.9rem; }
"#;

#[cfg(test)]
mod tests;
