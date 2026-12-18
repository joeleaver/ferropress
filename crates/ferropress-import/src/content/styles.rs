//! Block styles: a look the old site gave a block, mapped to a style the active theme
//! declares (`docs/design/block-styles.md`).
//!
//! Two signals name a style. WordPress's own block style, the `is-style-<name>` class
//! (`is-style-rounded` on an image, `is-style-outline` on a button), names `<name>`. A
//! *decorated container*, meaning a layout or a cell (a columns block, a column, a row
//! or a group) with a background colour or gradient, a border, a radius or a shadow,
//! names `card`, the one well-known pattern. A block wears the first one the theme
//! declares for its kind ([`Styles`], which the caller backs with the active theme).
//! When none is declared, the look is reported (`style_dropped`), naming what was lost.
//! The style is decided where the block of that kind is made
//! ([`Converter::block_style`]); a conversion that makes none reports the look instead
//! ([`Converter::look_not_kept`]), so each look is worn or reported once.
//!
//! [`container_style`] is the pure mapping: any source that knows a block's signals (a
//! page builder's module with a background and a shadow, say) maps through it the same
//! way.

use serde_json::Value;

use super::Converter;
use super::buttons::STYLE_DROPPED;
use super::gutenberg::GBlock;
use crate::report::{Issue, Level};

/// The style a decorated container maps to.
pub const CARD: &str = "card";

/// What the active theme declares: its font sizes and text colours, and whether it has the style `name` for a block of kind
/// `kind` (a [`ferropress_core::BlockKind::type_name`], from
/// [`ferropress_core::STYLED_KINDS`]).
pub trait Styles {
    fn declares(&self, name: &str, kind: &str) -> bool;

    /// The name of the theme's font size that WordPress's size `slug` is
    /// ([`super::matching_size`]), if the theme declares it.
    fn font_size(&self, _slug: &str) -> Option<String> {
        None
    }

    /// The name of the theme's text colour that WordPress's colour `slug` is
    /// ([`super::matching_color`]), if the theme declares it.
    fn color(&self, _slug: &str) -> Option<String> {
        None
    }
}

/// A theme that declares no styles, font sizes or colours: every look is reported, none
/// kept.
pub struct NoStyles;

impl Styles for NoStyles {
    fn declares(&self, _: &str, _: &str) -> bool {
        false
    }
}

/// What about a block's look can name a style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signals {
    /// Its block style, from an `is-style-<name>` class (`is-style-default` is none).
    pub named: Option<String>,
    /// What decorates it, as a container: `background`, `gradient`, `border`, `radius`,
    /// `shadow`, each once.
    pub decorations: Vec<&'static str>,
}

impl Signals {
    /// A block-editor block's signals: its `className` and its colour, border and
    /// shadow attributes.
    pub fn of_block(b: &GBlock) -> Self {
        let named = b.attr_str("className").and_then(|classes| {
            classes
                .split_whitespace()
                .filter_map(|c| c.strip_prefix("is-style-"))
                .find(|n| !n.is_empty() && *n != "default")
                .map(str::to_owned)
        });
        let style = b.attrs.get("style");
        let set = |v: Option<&Value>| v.is_some_and(|v| !v.is_null() && v != "");
        let at = |path: &[&str]| path.iter().try_fold(style?, |v, k| v.get(k));
        let mut decorations = Vec::new();
        if set(b.attrs.get("backgroundColor")) || set(at(&["color", "background"])) {
            decorations.push("background");
        }
        if set(b.attrs.get("gradient")) || set(at(&["color", "gradient"])) {
            decorations.push("gradient");
        }
        let border = at(&["border"]).and_then(Value::as_object);
        let border_edge = border.is_some_and(|o| o.keys().any(|k| k != "radius"));
        if set(b.attrs.get("borderColor")) || border_edge {
            decorations.push("border");
        }
        if border.is_some_and(|o| set(o.get("radius"))) {
            decorations.push("radius");
        }
        if set(at(&["shadow"])) || set(b.attrs.get("shadow")) {
            decorations.push("shadow");
        }
        Signals { named, decorations }
    }

    pub fn is_empty(&self) -> bool {
        self.named.is_none() && self.decorations.is_empty()
    }
}

/// The style a block of kind `kind` with `signals` wears under `styles`: its named block
/// style when the theme declares it, else `card` for a decorated container (a `layout`
/// or `cell`) when the theme declares that. `None`: nothing maps.
pub fn container_style(styles: &dyn Styles, kind: &str, signals: &Signals) -> Option<String> {
    let named = signals
        .named
        .as_deref()
        .filter(|n| styles.declares(n, kind));
    let card = (matches!(kind, "layout" | "cell")
        && !signals.decorations.is_empty()
        && styles.declares(CARD, kind))
    .then_some(CARD);
    named.or(card).map(str::to_owned)
}

/// `a` or `an`, for `word`.
fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

impl Converter<'_, '_> {
    /// The style `b` (converted as a block of kind `kind`) wears under the active theme,
    /// or a `style_dropped` note naming the look that has no style here.
    pub(crate) fn block_style(&mut self, b: &GBlock, kind: &str) -> Option<String> {
        self.look_of(b, kind, true)
    }

    /// The report of `b`'s look when nothing of kind `kind` was made of it that could
    /// wear a style (a layout flattened, say).
    pub(crate) fn look_not_kept(&mut self, b: &GBlock, kind: &str) {
        self.look_of(b, kind, false);
    }

    /// [`Self::block_style`], or with `mappable` false (`b` did not become a block of
    /// its kind, so nothing can wear the style) only the report of what was lost. What
    /// the style kept is not reported; anything else of the look is (a named block style
    /// the theme lacks, when the decorations became a `card`).
    fn look_of(&mut self, b: &GBlock, kind: &str, mappable: bool) -> Option<String> {
        let signals = Signals::of_block(b);
        if signals.is_empty() {
            return None;
        }
        let kept = mappable
            .then(|| container_style(self.ctx.styles, kind, &signals))
            .flatten();
        // Only a container's decorations name a style; an image's or a button's are
        // the theme's to draw, and reported where they are read.
        let container = matches!(kind, "layout" | "cell");
        let mut lost = Vec::new();
        if let Some(name) = signals.named.as_ref().filter(|n| kept.as_ref() != Some(*n)) {
            lost.push(format!("its block style {name:?}"));
        }
        if container && kept.is_none() && !signals.decorations.is_empty() {
            lost.push(format!("its {}", signals.decorations.join(", ")));
        }
        if !lost.is_empty() {
            let what = b.name.trim_start_matches("core/");
            let why = if mappable {
                format!(
                    "the active theme declares no matching block style for {} {kind}",
                    article(kind)
                )
            } else {
                format!(
                    "it did not become {} {kind} that could wear a style",
                    article(kind)
                )
            };
            self.issue(
                Issue::new(
                    Level::Note,
                    STYLE_DROPPED,
                    format!(
                        "{} {what} block's look ({}) was not kept: {why}",
                        article(what),
                        lost.join("; ")
                    ),
                )
                .with_detail(b.opener()),
            );
        }
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Declares(&'static [(&'static str, &'static str)]);
    impl Styles for Declares {
        fn declares(&self, name: &str, kind: &str) -> bool {
            self.0.contains(&(name, kind))
        }
    }

    fn signals(attrs: &str) -> Signals {
        let html = format!("<!-- wp:group {attrs} --><div></div><!-- /wp:group -->");
        Signals::of_block(&super::super::gutenberg::parse(&html)[0])
    }

    #[test]
    fn a_blocks_signals_are_its_style_class_and_decorations() {
        let s = signals(
            r##"{"className":"x is-style-default is-style-soft","backgroundColor":"pale","style":{"border":{"radius":"8px","width":"1px"},"shadow":"var:preset|shadow|natural"}}"##,
        );
        assert_eq!(s.named.as_deref(), Some("soft"));
        assert_eq!(s.decorations, ["background", "border", "radius", "shadow"]);
        let s = signals(r##"{"style":{"color":{"gradient":"linear-gradient(red,blue)"}}}"##);
        assert_eq!(s.decorations, ["gradient"]);
        assert!(signals(r#"{"className":"is-style-default"}"#).is_empty());
        assert!(signals(r#"{"style":{"border":{"radius":""}}}"#).is_empty());
    }

    #[test]
    fn a_named_style_wins_then_card_for_a_decorated_container() {
        let styles = Declares(&[("soft", "cell"), (CARD, "cell"), (CARD, "layout")]);
        let both = signals(r##"{"className":"is-style-soft","backgroundColor":"pale"}"##);
        assert_eq!(
            container_style(&styles, "cell", &both).as_deref(),
            Some("soft")
        );
        assert_eq!(
            container_style(&styles, "layout", &both).as_deref(),
            Some(CARD)
        );
        // Not a container: decorations name nothing.
        let decorated = signals(r##"{"backgroundColor":"pale"}"##);
        assert_eq!(container_style(&styles, "image", &decorated), None);
        assert_eq!(container_style(&NoStyles, "cell", &decorated), None);
    }
}
