//! Font sizes a theme declares: the named sizes (`small`, `large`) a paragraph or heading
//! takes by name (its `font_size`, [`ferropress_core::BlockKind::Paragraph`]) and the
//! theme's CSS draws, as `.fp-size-<name>` (`docs/design/font-sizes.md`). Declared in
//! `theme.toml`, in the order the editor's Size menu lists them:
//!
//! ```toml
//! [[font_sizes]]
//! name = "medium"
//! label = "Medium"
//! ```
//!
//! A name follows [`ferropress_core::is_font_size_name`] and is declared once; a blank
//! label falls back to the name. At most [`MAX_FONT_SIZES`] may be declared. A bad entry
//! refuses the theme at load, as a bad block style does. How large a size is stays in the
//! CSS: the manifest never says, so the two can't disagree.

use ferropress_core::{STYLE_NAME_MAX, is_font_size_name};
use serde::{Deserialize, Serialize};

/// The most font sizes a theme may declare.
pub const MAX_FONT_SIZES: usize = 32;

/// One `[[font_sizes]]` table as written. Unknown keys are refused, so a key that means
/// nothing here (`size = "2rem"`) fails the load rather than being silently ignored.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawFontSize {
    name: String,
    label: Option<String>,
}

/// A font size the theme declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FontSizeOption {
    /// The name a paragraph or heading stores (`x-large`), and its class
    /// (`fp-size-x-large`).
    pub name: String,
    /// What the editor shows (`Extra large`).
    pub label: String,
}

/// Validate a manifest's `[[font_sizes]]` into sizes, in the order written.
pub(crate) fn from_manifest(
    sizes: Option<Vec<RawFontSize>>,
) -> Result<Vec<FontSizeOption>, String> {
    let sizes = sizes.unwrap_or_default();
    if sizes.len() > MAX_FONT_SIZES {
        return Err(format!(
            "[[font_sizes]] declares {} sizes; a theme may declare at most {MAX_FONT_SIZES}",
            sizes.len()
        ));
    }
    let mut out: Vec<FontSizeOption> = Vec::with_capacity(sizes.len());
    for RawFontSize { name, label } in sizes {
        if !is_font_size_name(&name) {
            return Err(format!(
                "invalid font size name {name:?} in [[font_sizes]] (expected lowercase letters \
                 and digits joined by single hyphens, at most {STYLE_NAME_MAX} bytes)"
            ));
        }
        if out.iter().any(|s| s.name == name) {
            return Err(format!("[[font_sizes]] declares {name:?} twice"));
        }
        let label = label
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| name.clone());
        out.push(FontSizeOption { name, label });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(toml_text: &str) -> Result<Vec<FontSizeOption>, String> {
        #[derive(Deserialize)]
        struct M {
            font_sizes: Option<Vec<RawFontSize>>,
        }
        let m: M = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        from_manifest(m.font_sizes)
    }

    #[test]
    fn sizes_load_in_the_order_written() {
        let sizes = parse(
            "[[font_sizes]]\nname = \"small\"\nlabel = \" Small \"\n\
             [[font_sizes]]\nname = \"large\"\n\
             [[font_sizes]]\nname = \"2xl\"\nlabel = \" \"\n",
        )
        .unwrap();
        let got: Vec<(&str, &str)> = sizes
            .iter()
            .map(|s| (s.name.as_str(), s.label.as_str()))
            .collect();
        assert_eq!(
            got,
            [("small", "Small"), ("large", "large"), ("2xl", "2xl")]
        );
        assert_eq!(parse("").unwrap(), []);
    }

    #[test]
    fn a_bad_entry_refuses_the_theme_naming_it() {
        let cases = [
            (
                "[[font_sizes]]\nname = \"X Large\"\n",
                "invalid font size name \"X Large\"",
            ),
            (
                "[[font_sizes]]\nname = \"big\"\n[[font_sizes]]\nname = \"big\"\n",
                "declares \"big\" twice",
            ),
            (
                "[[font_sizes]]\nname = \"big\"\nsize = \"2rem\"\n",
                "unknown field `size`",
            ),
            ("[[font_sizes]]\nlabel = \"Big\"\n", "missing field `name`"),
        ];
        for (manifest, want) in cases {
            let err = parse(manifest).unwrap_err();
            assert!(err.contains(want), "{manifest}: {err}");
        }
        let many: String = (0..=MAX_FONT_SIZES)
            .map(|i| format!("[[font_sizes]]\nname = \"s{i}\"\n"))
            .collect();
        assert!(parse(&many).unwrap_err().contains("at most 32"));
    }
}
