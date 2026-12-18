//! Text colours a theme declares: the named colours (`accent`, `sea`) an inline run takes
//! by name (its `color`, [`ferropress_core::TextColor`]) and the theme's CSS draws, as
//! `.fp-color-<name>`. Declared in `theme.toml`, in the order the editor's colour menu
//! lists them:
//!
//! ```toml
//! [[colors]]
//! name = "accent"
//! label = "Accent"
//! swatch = "#b23a48"
//! ```
//!
//! A name follows [`ferropress_core::is_color_name`] (lowercase letters only) and is
//! declared once; a blank label falls back to the name. `swatch` is the colour the editor
//! shows the words in and its menu draws, `#rrggbb` (any case, stored lowercase): the
//! editor doesn't load the theme's CSS, so the manifest says what the CSS draws, and the
//! two should agree. At most [`MAX_COLORS`] may be declared. A bad entry refuses the theme
//! at load, as a bad font size does.

use ferropress_core::{COLOR_NAME_MAX, is_color_name, is_hex_color};
use serde::{Deserialize, Serialize};

/// The most text colours a theme may declare.
pub const MAX_COLORS: usize = 32;

/// One `[[colors]]` table as written. Unknown keys are refused, so a key that means nothing
/// here (`color = "red"`) fails the load rather than being silently ignored.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawColor {
    name: String,
    label: Option<String>,
    swatch: String,
}

/// A text colour the theme declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ColorOption {
    /// The name a run stores (`accent`), and its class (`fp-color-accent`).
    pub name: String,
    /// What the editor shows (`Accent`).
    pub label: String,
    /// The colour the editor draws it in, `#rrggbb`.
    pub swatch: String,
}

/// Validate a manifest's `[[colors]]` into colours, in the order written.
pub(crate) fn from_manifest(colors: Option<Vec<RawColor>>) -> Result<Vec<ColorOption>, String> {
    let colors = colors.unwrap_or_default();
    if colors.len() > MAX_COLORS {
        return Err(format!(
            "[[colors]] declares {} colours; a theme may declare at most {MAX_COLORS}",
            colors.len()
        ));
    }
    let mut out: Vec<ColorOption> = Vec::with_capacity(colors.len());
    for RawColor {
        name,
        label,
        swatch,
    } in colors
    {
        if !is_color_name(&name) {
            return Err(format!(
                "invalid colour name {name:?} in [[colors]] (expected lowercase letters only, \
                 no digits, hyphens or spaces, at most {COLOR_NAME_MAX} bytes)"
            ));
        }
        if out.iter().any(|c| c.name == name) {
            return Err(format!("[[colors]] declares {name:?} twice"));
        }
        let lower = swatch.trim().to_ascii_lowercase();
        if !(is_hex_color(&lower) && lower.len() == 7) {
            return Err(format!(
                "invalid swatch {swatch:?} for the colour {name:?} in [[colors]] (expected \
                 #rrggbb)"
            ));
        }
        let label = label
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| name.clone());
        out.push(ColorOption {
            name,
            label,
            swatch: lower,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(toml_text: &str) -> Result<Vec<ColorOption>, String> {
        #[derive(Deserialize)]
        struct M {
            colors: Option<Vec<RawColor>>,
        }
        let m: M = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        from_manifest(m.colors)
    }

    #[test]
    fn colours_load_in_the_order_written() {
        let colors = parse(
            "[[colors]]\nname = \"accent\"\nlabel = \" Accent \"\nswatch = \"#B23A48\"\n\
             [[colors]]\nname = \"sea\"\nswatch = \" #2f5e8c \"\n",
        )
        .unwrap();
        let got: Vec<(&str, &str, &str)> = colors
            .iter()
            .map(|c| (c.name.as_str(), c.label.as_str(), c.swatch.as_str()))
            .collect();
        assert_eq!(
            got,
            [("accent", "Accent", "#b23a48"), ("sea", "sea", "#2f5e8c")]
        );
        assert_eq!(parse("").unwrap(), []);
    }

    #[test]
    fn a_bad_entry_refuses_the_theme_naming_it() {
        let s = "swatch = \"#000000\"\n";
        let cases = [
            (
                format!("[[colors]]\nname = \"vivid-red\"\n{s}"),
                "invalid colour name \"vivid-red\"",
            ),
            (
                format!("[[colors]]\nname = \"red2\"\n{s}"),
                "lowercase letters only",
            ),
            (
                format!("[[colors]]\nname = \"Accent\"\n{s}"),
                "invalid colour name",
            ),
            (
                format!("[[colors]]\nname = \"sea\"\n{s}[[colors]]\nname = \"sea\"\n{s}"),
                "declares \"sea\" twice",
            ),
            (
                "[[colors]]\nname = \"sea\"\nswatch = \"blue\"\n".to_owned(),
                "invalid swatch \"blue\"",
            ),
            (
                "[[colors]]\nname = \"sea\"\nswatch = \"#00f\"\n".to_owned(),
                "expected #rrggbb",
            ),
            (
                "[[colors]]\nname = \"sea\"\nswatch = \"#0000ff80\"\n".to_owned(),
                "expected #rrggbb",
            ),
            (
                "[[colors]]\nname = \"sea\"\n".to_owned(),
                "missing field `swatch`",
            ),
            (
                format!("[[colors]]\nname = \"sea\"\ncolor = \"x\"\n{s}"),
                "unknown field `color`",
            ),
        ];
        for (manifest, want) in cases {
            let err = parse(&manifest).unwrap_err();
            assert!(err.contains(want), "{manifest}: {err}");
        }
        let many: String = (0..=MAX_COLORS)
            .map(|i| {
                let name: String = std::iter::repeat_n('a', i + 1).collect();
                format!("[[colors]]\nname = \"{name}\"\n{s}")
            })
            .collect();
        assert!(parse(&many).unwrap_err().contains("at most 32"));
    }
}
