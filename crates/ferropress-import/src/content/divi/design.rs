//! A Divi module's design settings: what of its look names a style, and what is dropped.
//!
//! Every Divi module carries its own design: colours, fonts, spacing, borders, shadows,
//! animation, custom CSS, each in a setting of its own (`background_color`,
//! `header_font`, `custom_padding`, `text_font_size_tablet`…). Ferropress's theme draws
//! the page, so none of it is kept. A boxed row or column (a background, a border, a
//! radius, a shadow) names the `card` style ([`decorations`], [`Converter::divi_look`]);
//! everything else of the design is collected by name ([`Converter::divi_settings`]) and
//! reported once for the whole body ([`Converter::divi_report`]), not once per setting.

use super::super::Signals;
use super::super::buttons::STYLE_DROPPED;
use super::Module;
use crate::content::Converter;
use crate::report::{Issue, Level};

/// The code of the one note a body's dropped design settings get.
pub(crate) const DIVI_DESIGN_DROPPED: &str = "divi_design_dropped";

/// The builder's own bookkeeping: which version saved a module, its presets, its name in
/// the builder, its CSS hooks. Nothing of the page's content or look.
const BOOKKEEPING: [&str; 22] = [
    "_builder_version",
    "_module_preset",
    "_dynamic_attributes",
    "_unique_id",
    "_i",
    "_address",
    "fb_built",
    "theme_builder_area",
    "global_colors_info",
    "global_module",
    "global_parent",
    "saved_tabs",
    "template_type",
    "hover_enabled",
    "sticky_enabled",
    "admin_label",
    "module_id",
    "module_class",
    "collapsed",
    "locked",
    "prev_background_color",
    "saved_specialty_column_type",
];

/// Settings that end so are bookkeeping too (`text_orientation_last_edited`).
const BOOKKEEPING_SUFFIXES: [&str; 2] = ["_last_edited", "__hover_enabled"];

fn is_bookkeeping(key: &str) -> bool {
    BOOKKEEPING.contains(&key)
        || key == "next_background_color"
        || BOOKKEEPING_SUFFIXES.iter().any(|s| key.ends_with(s))
}

/// Whether a setting is part of a container's boxed look ([`decorations`]).
fn is_decoration(key: &str) -> bool {
    key == "background_color"
        || key == "background_enable_color"
        || key == "use_background_color_gradient"
        || key.starts_with("background_color_gradient_")
        || key.starts_with("border_")
        || key.starts_with("box_shadow_")
}

/// Whether a value sets nothing: a zero width, a transparent colour.
fn is_nothing(value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    v.is_empty()
        || v == "transparent"
        || v == "none"
        || v.trim_end_matches("px").trim_end_matches(".0") == "0"
        || (v.starts_with("rgba(") && v.replace(' ', "").ends_with(",0)"))
}

/// What boxes a Divi row or column, as a style's [`Signals`]: a background colour or
/// gradient, a border, a radius, a shadow.
pub(crate) fn decorations(m: &Module) -> Signals {
    let set = |key: &str| m.attr(key).is_some_and(|v| !is_nothing(v));
    let mut decorations = Vec::new();
    if set("background_color") && m.attr("background_enable_color") != Some("off") {
        decorations.push("background");
    }
    if m.on("use_background_color_gradient") {
        decorations.push("gradient");
    }
    let border = m.attrs.iter().any(|(k, v)| {
        (k.starts_with("border_width_") || k.starts_with("border_color_")) && !is_nothing(v)
    });
    if border {
        decorations.push("border");
    }
    // `on|8px|8px|8px|8px`: whether the corners are linked, then each corner.
    let radius = m
        .attr("border_radii")
        .is_some_and(|r| r.split('|').skip(1).any(|c| !is_nothing(c)));
    if radius {
        decorations.push("radius");
    }
    if set("box_shadow_style") {
        decorations.push("shadow");
    }
    Signals {
        named: None,
        decorations,
    }
}

/// Whether a module is one whose boxed look maps to a style (a row or column, or a
/// specialty section, which becomes a layout).
fn is_container(m: &Module) -> bool {
    matches!(
        m.name.as_str(),
        "et_pb_row" | "et_pb_row_inner" | "et_pb_column" | "et_pb_column_inner"
    ) || (m.name == "et_pb_section" && m.on("specialty"))
}

impl Converter<'_, '_> {
    /// Note `m`'s design settings, all but those in `kept` (what its conversion carried
    /// over), its bookkeeping and, for a row or column, its boxed look (mapped to a style
    /// or reported apart by [`Self::divi_look`]).
    pub(crate) fn divi_settings(&mut self, m: &Module, kept: &[&str]) {
        let container = is_container(m);
        for (key, value) in &m.attrs {
            if value.trim().is_empty()
                || kept.contains(&key.as_str())
                || (key == "disabled_on" && !value.split('|').any(|p| p == "on"))
                || is_bookkeeping(key)
                || (container && is_decoration(key))
            {
                continue;
            }
            self.divi.design.insert(key.clone());
        }
    }

    /// A row's or column's boxed look (`signals`), as the block of kind `kind` made of it
    /// wears it: nothing to say when it wears `kept`, else a `style_dropped` note naming
    /// what was lost and why: the theme declares no style for it (`mappable`), or nothing
    /// was made of it that could wear one.
    pub(crate) fn divi_look(
        &mut self,
        m: &Module,
        kind: &str,
        signals: &Signals,
        kept: Option<&String>,
        mappable: bool,
    ) {
        if signals.is_empty() || kept.is_some() {
            return;
        }
        let why = if mappable {
            format!("the active theme declares no matching block style for a {kind}")
        } else {
            format!("it did not become a {kind} that could wear a style")
        };
        self.issue(
            Issue::new(
                Level::Note,
                STYLE_DROPPED,
                format!(
                    "a Divi {}'s look (its {}) was not kept: {why}",
                    m.label(),
                    signals.decorations.join(", ")
                ),
            )
            .with_detail(&m.opener),
        );
    }

    /// The body's one note of the design settings it dropped, if it dropped any.
    pub(crate) fn divi_report(&mut self) {
        if self.divi.design.is_empty() {
            return;
        }
        let names = std::mem::take(&mut self.divi.design);
        let n = names.len();
        let list = names.into_iter().collect::<Vec<_>>().join(", ");
        self.issue(
            Issue::new(
                Level::Note,
                DIVI_DESIGN_DROPPED,
                format!(
                    "the Divi Builder's design settings ({n} of them, such as colours, fonts and \
                     spacing) were not kept; the theme draws the page"
                ),
            )
            .with_detail(&list),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Piece, pieces};
    use super::*;

    fn module(s: &str) -> Module {
        match pieces(s).remove(0) {
            Piece::Module(m) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_boxed_column_is_decorated() {
        let m = module(
            "[et_pb_column type=\"1_3\" background_color=\"#ffffff\" border_radii=\"on|8px|8px|8px|8px\" box_shadow_style=\"preset1\" border_width_all=\"0px\"][/et_pb_column]",
        );
        assert_eq!(
            decorations(&m).decorations,
            ["background", "radius", "shadow"]
        );
        let plain = module(
            "[et_pb_column type=\"1_3\" background_color=\"rgba(0,0,0,0)\" border_radii=\"on|0px|0px|0px|0px\" box_shadow_style=\"none\"][/et_pb_column]",
        );
        assert!(decorations(&plain).is_empty());
    }

    #[test]
    fn bookkeeping_is_not_design() {
        for key in [
            "_builder_version",
            "text_orientation_last_edited",
            "module_class",
        ] {
            assert!(is_bookkeeping(key), "{key}");
        }
        for key in ["header_font", "custom_padding", "text_font_size_tablet"] {
            assert!(!is_bookkeeping(key), "{key}");
        }
    }
}
