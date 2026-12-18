//! A run's text colour as the editor's `text_color` mark, and back.
//!
//! A run's colour is a theme's colour name or an exact `#rrggbb[aa]`
//! ([`ferropress_core::TextColor`]). The mark's `color` attribute is what the editor
//! draws as the words' CSS `color`, so:
//!
//! * **in the admin editor**, a theme colour is `var(--fp-color-NAME)`, a variable the
//!   admin defines from the active theme's swatches, so the words show in it; a name the
//!   theme doesn't declare has no variable, and the words show as normal text but keep it;
//! * **in Markdown** (`<span style="color:C">`), a theme colour is its bare name: a
//!   letters-only value is always a theme colour, never a CSS keyword
//!   (`docs/themes.md`, *Colours*);
//! * an exact colour is itself in both.
//!
//! Back from either, each of those is the run's colour again, and so is any other
//! colour CSS draws exactly (`rgb(…)`, `#ABC`), as its `#rrggbb[aa]`: a colour pasted
//! into the editor keeps what it showed. In the editor that includes a CSS colour name
//! (`red`, from pasted HTML): the editor writes every theme colour as its variable, so a
//! bare name there is CSS, and becomes its exact colour ([`editor_run_color`]). A value
//! that is none of these is dropped, the words kept.

use ferropress_core::{TextColor, exact_css_color, is_color_name};
use rinch_editor_core::serialize::{DocNode, JsonAttr};

/// The prefix of a theme colour's variable in the admin editor.
const VAR_PREFIX: &str = "var(--fp-color-";

/// The editor mark's `color` for a run's `color`, or `None` when it is no text colour
/// (a body the validator would refuse).
pub fn mark_color(color: &str, editor: bool) -> Option<String> {
    match TextColor::parse(color)? {
        TextColor::Theme(name) if editor => Some(format!("{VAR_PREFIX}{name})")),
        TextColor::Theme(name) => Some(name.to_owned()),
        TextColor::Exact(hex) => Some(hex.to_owned()),
    }
}

/// A run's `color` for the editor mark's `color`, or `None` when it draws no colour
/// the body can keep.
pub fn run_color(mark: &str) -> Option<String> {
    let mark = mark.trim();
    if let Some(name) = mark
        .strip_prefix(VAR_PREFIX)
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return is_color_name(name).then(|| name.to_owned());
    }
    // Letters alone name a theme colour, never a CSS one: `red` is the theme's `red`, and
    // `Red`, which no theme can name, is no colour rather than CSS's red.
    if is_letters(mark) {
        return is_color_name(mark).then(|| mark.to_owned());
    }
    exact_css_color(mark)
}

fn is_letters(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic())
}

/// A run's `color` for the admin editor's mark's `color`: as [`run_color`], except that a
/// bare letters-only value is a CSS colour name (`red` is `#ff0000`), since the editor
/// writes a theme colour as its variable.
pub fn editor_run_color(mark: &str) -> Option<String> {
    let mark = mark.trim();
    if is_letters(mark) {
        return exact_css_color(mark);
    }
    run_color(mark)
}

/// Put every `text_color` mark in the admin editor's `doc` in the form a run keeps
/// ([`editor_run_color`]), which [`run_color`] then reads as it is; a mark of no colour
/// a run keeps comes off, its words kept.
pub(crate) fn editor_marks_to_runs(doc: &mut DocNode) {
    doc.marks.retain_mut(|mark| {
        if mark.mark_type != "text_color" {
            return true;
        }
        let kept = match mark.attrs.get("color") {
            Some(JsonAttr::Str(c)) => editor_run_color(c),
            _ => None,
        };
        match kept {
            Some(kept) => {
                mark.attrs.insert("color".to_owned(), JsonAttr::Str(kept));
                true
            }
            None => false,
        }
    });
    for child in &mut doc.content {
        editor_marks_to_runs(child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_colour_is_a_variable_in_the_editor_and_its_name_in_markdown() {
        assert_eq!(
            mark_color("accent", true).as_deref(),
            Some("var(--fp-color-accent)")
        );
        assert_eq!(mark_color("accent", false).as_deref(), Some("accent"));
        assert_eq!(
            run_color("var(--fp-color-accent)").as_deref(),
            Some("accent")
        );
        assert_eq!(run_color("accent").as_deref(), Some("accent"));
        // Letters alone are never a CSS colour here.
        assert_eq!(run_color("red").as_deref(), Some("red"));
        assert_eq!(run_color("Red"), None);
        assert_eq!(run_color("TEAL"), None);
    }

    #[test]
    fn an_exact_colour_is_itself_both_ways() {
        for editor in [true, false] {
            assert_eq!(mark_color("#33cccc", editor).as_deref(), Some("#33cccc"));
        }
        assert_eq!(run_color("#33cccc").as_deref(), Some("#33cccc"));
    }

    #[test]
    fn a_pasted_css_colour_keeps_what_it_showed() {
        assert_eq!(run_color("#3CC").as_deref(), Some("#33cccc"));
        assert_eq!(run_color("rgb(51, 204, 204)").as_deref(), Some("#33cccc"));
        assert_eq!(run_color(" #33CCCC ").as_deref(), Some("#33cccc"));
    }

    #[test]
    fn in_the_editor_a_bare_name_is_css_and_a_variable_the_themes() {
        assert_eq!(editor_run_color("red").as_deref(), Some("#ff0000"));
        assert_eq!(editor_run_color("Teal").as_deref(), Some("#008080"));
        assert_eq!(editor_run_color("accent"), None);
        assert_eq!(
            editor_run_color("var(--fp-color-accent)").as_deref(),
            Some("accent")
        );
        assert_eq!(editor_run_color("#3CC").as_deref(), Some("#33cccc"));
        // What it gives, `run_color` reads as it is.
        for mark in ["red", "var(--fp-color-accent)", "rgb(1, 2, 3)"] {
            let kept = editor_run_color(mark).unwrap();
            assert_eq!(run_color(&kept).as_deref(), Some(kept.as_str()), "{mark}");
        }
    }

    #[test]
    fn a_value_that_is_no_colour_is_dropped() {
        for bad in [
            "",
            "var(--fp-color-Accent)",
            "var(--fp-color-a-b)",
            "var(--other)",
            "red;background:url(x)",
            "expression(alert(1))",
            "accent1",
        ] {
            assert_eq!(run_color(bad), None, "{bad}");
        }
        for bad in ["Accent", "#33CCCC", "red;x", "", "#fff"] {
            assert_eq!(mark_color(bad, true), None, "{bad}");
        }
    }
}
