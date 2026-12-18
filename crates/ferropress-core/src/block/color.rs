//! Text colour: the colour an [`InlineRun`](super::InlineRun) wears, as its `color`.
//!
//! A colour is one of two things, told apart by its first byte:
//!
//! - **a theme colour's name** (`accent`, `sea`): lowercase ASCII letters only, at most
//!   [`COLOR_NAME_MAX`] bytes. The theme declares its colours (`[[colors]]` in
//!   `theme.toml`) and its CSS draws each as `.fp-color-<name>`. A name the active theme
//!   doesn't declare is kept in the body and shows as the theme's own text colour.
//!   Letters only, with no hyphens or digits, so a name passes unchanged through the
//!   editor's Markdown (whose `<span style="color:…">` takes a bare word). Such a word is
//!   also a CSS colour keyword (`red`), but in a body it always means the theme's colour
//!   of that name, never CSS's: the importer turns a CSS keyword into its hex value;
//! - **an exact colour** an author chose elsewhere, kept as they saw it: `#rrggbb`, or
//!   `#rrggbbaa` with an alpha byte, in lowercase hex.
//!
//! Nothing else is a colour: a save refuses it ([`super::BlockTree::validate`]), and the
//! renderer, which checks again, writes no colour for it.

/// The longest a theme colour's name may be, in bytes.
pub const COLOR_NAME_MAX: usize = 40;

/// Whether `name` is a theme colour's name: 1 to [`COLOR_NAME_MAX`] lowercase ASCII
/// letters. Safe as part of a class (`fp-color-<name>`).
pub fn is_color_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= COLOR_NAME_MAX && name.bytes().all(|b| b.is_ascii_lowercase())
}

/// Whether `value` is an exact colour: `#` and 6 or 8 lowercase hex digits. Safe inside
/// a `style` attribute (`color:#33cccc`).
pub fn is_hex_color(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 6 | 8)
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Whether `value` is a text colour a run may wear: a [theme colour's name](is_color_name)
/// or an [exact colour](is_hex_color).
pub fn is_text_color(value: &str) -> bool {
    is_color_name(value) || is_hex_color(value)
}

/// A text colour, read: which of the two forms it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextColor<'a> {
    /// A theme colour's name.
    Theme(&'a str),
    /// An exact colour, `#rrggbb` or `#rrggbbaa`.
    Exact(&'a str),
}

impl<'a> TextColor<'a> {
    /// `value` read as a text colour, or `None` when it is neither form.
    pub fn parse(value: &'a str) -> Option<Self> {
        if is_color_name(value) {
            Some(Self::Theme(value))
        } else if is_hex_color(value) {
            Some(Self::Exact(value))
        } else {
            None
        }
    }
}

/// What a save says of a colour it refuses.
pub(super) const COLOR_RULE: &str = "a text colour is a theme colour's name (lowercase \
     letters only, at most 40 bytes) or an exact colour (# and 6 or 8 lowercase hex digits)";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_lowercase_letters_only() {
        for good in ["accent", "sea", "vividred", &"x".repeat(40)] {
            assert!(is_color_name(good), "{good}");
            assert_eq!(TextColor::parse(good), Some(TextColor::Theme(good)));
        }
        for bad in [
            "",
            "Accent",
            "vivid-red",
            "red2",
            "x y",
            "é",
            &"x".repeat(41),
        ] {
            assert!(!is_color_name(bad), "{bad}");
        }
    }

    #[test]
    fn an_exact_colour_is_six_or_eight_lowercase_hex_digits() {
        for good in ["#33cccc", "#000000", "#ff000080"] {
            assert!(is_hex_color(good), "{good}");
            assert_eq!(TextColor::parse(good), Some(TextColor::Exact(good)));
        }
        for bad in [
            "#fff", "#FF0000", "33cccc", "#33cccg", "#33cccc0", "##33cccc", "#",
        ] {
            assert!(!is_hex_color(bad), "{bad}");
        }
    }

    #[test]
    fn nothing_hostile_is_a_colour() {
        for bad in [
            "red;background:url(x)",
            "#000000;position:fixed",
            "red\" onmouseover=\"x",
            "var(--x)",
            "rgb(1,2,3)",
            "expression(alert(1))",
            "red</span><script>",
            "#00000\u{0}0",
            " red",
            "red ",
        ] {
            assert!(!is_text_color(bad), "{bad:?}");
            assert_eq!(TextColor::parse(bad), None);
        }
    }
}
