//! Block styles a theme declares: the named looks (`card`, `outline`) a block wears by
//! name ([`ferropress_core::Block::style`]) and the theme's CSS draws
//! (`docs/design/block-styles.md`). Declared in `theme.toml`:
//!
//! ```toml
//! [block_styles.card]
//! label = "Card"
//! blocks = ["cell", "layout"]
//! ```
//!
//! A name follows [`ferropress_core::is_style_name`]; `blocks` lists the kinds the style
//! applies to, each one that [takes a style](ferropress_core::takes_style); a blank label
//! falls back to the name. At most [`MAX_BLOCK_STYLES`] may be declared. A bad entry
//! refuses the theme at load, as a bad page template does. The editor offers a block the
//! styles declared for its kind; the importer maps to a declared style only.

use std::collections::BTreeMap;

use ferropress_core::{STYLE_NAME_MAX, STYLED_KINDS, is_style_name, takes_style};
use serde::{Deserialize, Serialize};

/// The most block styles a theme may declare.
pub const MAX_BLOCK_STYLES: usize = 32;

/// One `[block_styles.<name>]` table as written. Unknown keys are refused, so a misspelt
/// key (`kinds`) fails the load rather than being silently ignored.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawBlockStyle {
    label: Option<String>,
    blocks: Vec<String>,
}

/// A style the theme declares: its name, the label people see, and the kinds of block it
/// applies to (in [`STYLED_KINDS`] order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockStyleOption {
    /// The name a block stores (`card`), and its class (`fp-style-card`).
    pub name: String,
    /// What the editor shows (`Card`).
    pub label: String,
    /// The block kinds (`type` values) the style applies to.
    pub blocks: Vec<String>,
}

impl BlockStyleOption {
    /// Whether the style applies to a block of kind `type_name`.
    pub fn applies_to(&self, type_name: &str) -> bool {
        self.blocks.iter().any(|b| b == type_name)
    }
}

/// The style named `name` in `styles`, if it is declared for a block of kind `type_name`:
/// the one lookup the importer maps through.
pub fn declared_for<'a>(
    styles: &'a [BlockStyleOption],
    name: &str,
    type_name: &str,
) -> Option<&'a BlockStyleOption> {
    styles
        .iter()
        .find(|s| s.name == name && s.applies_to(type_name))
}

/// Validate a manifest's `[block_styles]` table into styles in name order.
pub(crate) fn from_manifest(
    table: Option<BTreeMap<String, RawBlockStyle>>,
) -> Result<Vec<BlockStyleOption>, String> {
    let table = table.unwrap_or_default();
    if table.len() > MAX_BLOCK_STYLES {
        return Err(format!(
            "[block_styles] declares {} styles; a theme may declare at most {MAX_BLOCK_STYLES}",
            table.len()
        ));
    }
    table
        .into_iter()
        .map(|(name, raw)| {
            if !is_style_name(&name) {
                return Err(format!(
                    "invalid block style name {name:?} in [block_styles] (expected lowercase \
                     letters and digits joined by single hyphens, at most {STYLE_NAME_MAX} bytes)"
                ));
            }
            if raw.blocks.is_empty() {
                return Err(format!(
                    "[block_styles.{name}] lists no blocks; name the kinds it applies to, from: {}",
                    STYLED_KINDS.join(", ")
                ));
            }
            if let Some(bad) = raw.blocks.iter().find(|b| !takes_style(b)) {
                return Err(format!(
                    "[block_styles.{name}] lists {bad:?}, which takes no style; a style applies \
                     to: {}",
                    STYLED_KINDS.join(", ")
                ));
            }
            let blocks = STYLED_KINDS
                .iter()
                .filter(|k| raw.blocks.iter().any(|b| b == *k))
                .map(|k| (*k).to_owned())
                .collect();
            let label = raw
                .label
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| name.clone());
            Ok(BlockStyleOption {
                name,
                label,
                blocks,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(toml_text: &str) -> Result<Vec<BlockStyleOption>, String> {
        #[derive(Deserialize)]
        struct M {
            block_styles: Option<BTreeMap<String, RawBlockStyle>>,
        }
        let m: M = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        from_manifest(m.block_styles)
    }

    #[test]
    fn styles_load_in_name_order_with_their_kinds_in_list_order() {
        let styles = parse(
            "[block_styles.outline]\nblocks = [\"button\"]\n\
             [block_styles.card]\nlabel = \" Card \"\nblocks = [\"layout\", \"cell\", \"cell\"]\n",
        )
        .unwrap();
        assert_eq!(
            styles,
            [
                BlockStyleOption {
                    name: "card".into(),
                    label: "Card".into(),
                    blocks: vec!["layout".into(), "cell".into()],
                },
                BlockStyleOption {
                    name: "outline".into(),
                    label: "outline".into(),
                    blocks: vec!["button".into()],
                },
            ]
        );
        assert!(declared_for(&styles, "card", "cell").is_some());
        assert!(declared_for(&styles, "card", "button").is_none());
        assert!(declared_for(&styles, "shadow", "cell").is_none());
        assert_eq!(parse("").unwrap(), []);
    }

    #[test]
    fn a_bad_entry_refuses_the_theme_naming_it() {
        let cases = [
            (
                "[block_styles.Card]\nblocks = [\"cell\"]\n",
                "invalid block style name \"Card\"",
            ),
            (
                "[block_styles.card]\nblocks = []\n",
                "[block_styles.card] lists no blocks",
            ),
            (
                "[block_styles.card]\nblocks = [\"paragraph\"]\n",
                "[block_styles.card] lists \"paragraph\", which takes no style",
            ),
            (
                "[block_styles.card]\nkinds = [\"cell\"]\n",
                "unknown field `kinds`",
            ),
            (
                "[block_styles.card]\nlabel = \"Card\"\n",
                "missing field `blocks`",
            ),
        ];
        for (manifest, want) in cases {
            let err = parse(manifest).unwrap_err();
            assert!(err.contains(want), "{manifest}: {err}");
        }
        let many: String = (0..=MAX_BLOCK_STYLES)
            .map(|i| format!("[block_styles.s{i}]\nblocks = [\"cell\"]\n"))
            .collect();
        assert!(parse(&many).unwrap_err().contains("at most 32"));
    }
}
