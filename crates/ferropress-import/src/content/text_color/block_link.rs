//! A block's own *Link* colour (`style.elements.link.color.text`), which WordPress draws
//! with a rule it writes when it shows the page, `.wp-elements-… a { color: … }`, and the
//! HTML the block saved doesn't have.
//!
//! WordPress puts the rule's class on the first tag the block shows, so the rule is for the
//! links in that element. A block converted from all its HTML gets the colour there, as an
//! attribute ([`LINK_COLOR_ATTR`]), and so does each block inside it; one whose pieces are
//! converted one by one has it as what is around each document read ([`Outside`]). What the
//! colour does to a link is in [`super`].

use super::super::Converter;
use super::super::gutenberg::{GBlock, Inner};
use super::super::text_look::is_transparent;
use super::{Color, PRESET, Setting};

/// The attribute [`GBlock::html_with_link_colors`] adds. No report shows it
/// ([`without_link_colors`]).
pub(super) const LINK_COLOR_ATTR: &str = "data-fp-link-color";

/// The most characters of a *Link* colour that are read: more than any colour has.
const VALUE_CHARS: usize = 200;

impl GBlock {
    /// [`Self::html`] to convert the block from: its *Link* colour, and that of each block
    /// in it, stands on the block's first tag as [`LINK_COLOR_ATTR`].
    pub(crate) fn html_with_link_colors(&self) -> String {
        let mut out = String::new();
        self.push_html_with_link_colors(&mut out, None);
        out
    }

    /// `around`: the colour of a block around this one that has shown no tag yet, so whose
    /// first tag is this block's (whose own colour then counts). Given back if there is no
    /// tag here either.
    fn push_html_with_link_colors(
        &self,
        out: &mut String,
        around: Option<String>,
    ) -> Option<String> {
        let own = self.link_color();
        let mut color = own.as_ref().or(around.as_ref()).cloned();
        let mut tagged = false;
        for piece in &self.inner {
            match piece {
                Inner::Html(h) => match first_tag_name_end(h).filter(|_| !tagged) {
                    Some(at) => {
                        tagged = true;
                        out.push_str(&h[..at]);
                        if let Some(value) = color.take() {
                            out.push_str(&format!(" {LINK_COLOR_ATTR}=\"{value}\""));
                        }
                        out.push_str(&h[at..]);
                    }
                    None => out.push_str(h),
                },
                Inner::Block(b) => {
                    let had = color.is_some();
                    color = b.push_html_with_link_colors(out, color);
                    tagged |= had && color.is_none();
                }
            }
        }
        around.filter(|_| color.is_some())
    }

    /// The block's *Link* colour, as CSS. The editor sets it along with the text colour while
    /// the two are the same.
    fn link_color(&self) -> Option<String> {
        let value = ["style", "elements", "link", "color", "text"]
            .iter()
            .try_fold(&self.attrs, |v, k| v.get(k))?
            .as_str()?
            .trim();
        // `var:preset|color|accent` is how a block's attributes write a palette colour.
        let value = match value.strip_prefix("var:preset|color|") {
            Some(slug) => format!("{PRESET}{slug})"),
            None => value.to_owned(),
        };
        // It is copied and compared for each block and link it is around, so one longer than
        // any colour is cut, and marked to stay no colour.
        let long = value.chars().nth(VALUE_CHARS).is_some();
        // It goes into an attribute, so a character no colour has becomes one that is safe
        // there, and the value stays no colour (and is reported).
        let mut value: String = value
            .chars()
            .take(VALUE_CHARS)
            .map(|c| match c {
                c if c.is_alphanumeric() => c,
                '#' | '(' | ')' | ',' | '.' | '%' | '/' | '-' | '_' | ' ' => c,
                _ => '?',
            })
            .collect();
        if long {
            value.push('?');
        }
        (!value.is_empty()).then_some(value)
    }

    /// Whether the block's attributes give it a background that shows.
    fn has_background(&self) -> bool {
        let color = self.attrs.get("style").and_then(|s| s.get("color"));
        let of = |key: &str| color.and_then(|c| c.get(key)).and_then(|v| v.as_str());
        ["backgroundColor", "gradient"]
            .iter()
            .any(|k| self.attr_str(k).is_some())
            || of("gradient").is_some()
            || of("background").is_some_and(|v| !is_transparent(&v.to_ascii_lowercase()))
    }
}

/// Where the name of the first start tag in `html` ends.
fn first_tag_name_end(html: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        at += html[at..].find('<')?;
        if html[at..].starts_with("<!--") {
            at += html[at..].find("-->")?;
        }
        at += 1;
        if html[at..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            let len = html[at..].find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))?;
            return Some(at + len);
        }
    }
}

/// `markup` as the export has it, without the attributes
/// [`GBlock::html_with_link_colors`] added.
pub(crate) fn without_link_colors(markup: &str) -> String {
    let added = format!(" {LINK_COLOR_ATTR}=\"");
    let mut pieces = markup.split(added.as_str());
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        out.push_str(piece.split_once('"').map_or("", |(_, rest)| rest));
    }
    out
}

/// What is around the documents being read: the *Link* colour of the block whose pieces
/// they are, if one is being converted piece by piece.
#[derive(Debug, Default)]
pub(crate) struct Outside {
    pub(super) link: Option<Setting>,
    /// Whether a link was drawn in it and doesn't keep it.
    pub(crate) lost: bool,
}

impl Converter<'_, '_> {
    /// Convert `b`, whose own blocks are converted one by one, with `convert`, and report
    /// its colours and font its text loses ([`Self::container_text_look`]): no colour of its
    /// is passed down, a *Link* colour included, which is lost on each link drawn in it.
    pub(crate) fn under_container<T>(
        &mut self,
        b: &GBlock,
        convert: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let text = self.container_text_look(b);
        self.under_link_color(b, false, text.as_deref(), convert)
    }

    /// Convert the words of `b`, which are not in its HTML, with `convert`: its links keep
    /// its *Link* colour.
    pub(crate) fn under_own_link_color<T>(
        &mut self,
        b: &GBlock,
        convert: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.under_link_color(b, !b.has_background(), None, convert)
    }

    /// `kept`: whether links keep the colour, where they can. `reported`: a colour whose loss
    /// is reported already, with this block.
    fn under_link_color<T>(
        &mut self,
        b: &GBlock,
        kept: bool,
        reported: Option<&str>,
        convert: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let Some(mut setting) = b.link_color().and_then(|v| self.setting(&v, true)) else {
            return convert(self);
        };
        if let Setting::Color(color) = &mut setting
            && !kept
        {
            *color = Color::clone(color).unkept().into();
        }
        let inner = Outside {
            link: Some(setting.clone()),
            lost: false,
        };
        let outer = std::mem::replace(&mut self.outside, inner);
        let out = convert(self);
        let lost = std::mem::replace(&mut self.outside, outer).lost;
        if let Setting::Color(color) = setting
            && lost
            && reported != Some(color.shown())
        {
            self.text_color_lost(color.shown(), b.opener().to_owned());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::gutenberg::parse;
    use super::*;

    fn html(body: &str) -> String {
        parse(body)[0].html_with_link_colors()
    }

    fn block(name: &str, color: &str, html: &str) -> String {
        format!(
            "<!-- wp:{name} {{\"style\":{{\"elements\":{{\"link\":{{\"color\":{{\"text\":\
             \"{color}\"}}}}}}}}}} -->{html}<!-- /wp:{name} -->"
        )
    }

    #[test]
    fn the_colour_goes_on_the_first_tag_a_block_shows() {
        for (saved, given) in [
            ("<p>a</p><p>b</p>", "<p @red>a</p><p>b</p>"),
            ("\n<p class=\"x\">a</p>", "\n<p @red class=\"x\">a</p>"),
            ("<!-- a <b> --><p>a</p>", "<!-- a <b> --><p @red>a</p>"),
            ("a < b </i> <hr/>", "a < b </i> <hr @red/>"),
            // No tag, or one that never ends.
            ("words é", "words é"),
            ("<p", "<p"),
            ("<é>", "<é>"),
            ("<!-- <p>", "<!-- <p>"),
        ] {
            let want = given.replace("@red", "data-fp-link-color=\"red\"");
            assert_eq!(html(&block("x/y", "red", saved)), want, "{saved}");
        }
    }

    #[test]
    fn a_block_that_shows_a_tag_first_takes_the_one_around_its_place() {
        let at = |color: &str| format!("data-fp-link-color=\"{color}\"");
        let inner = "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->";
        let plain = html(&block("x/y", "red", &format!("{inner}<i>b</i>")));
        assert_eq!(plain, format!("<p {}>a</p><i>b</i>", at("red")));
        // An inner block's own colour counts there, and the outer one goes nowhere else.
        let own = block("paragraph", "blue", "<p>a</p>");
        let both = html(&block("x/y", "red", &format!("{own}<i>b</i>")));
        assert_eq!(both, format!("<p {}>a</p><i>b</i>", at("blue")));
        // One with no tag leaves it for the next, and keeps its own to itself.
        let bare = block("x/z", "blue", "words");
        let after = html(&block("x/y", "red", &format!("{bare}<i>b</i>")));
        assert_eq!(after, format!("words<i {}>b</i>", at("red")));
    }

    #[test]
    fn a_value_longer_than_any_colour_is_cut_and_is_none() {
        let long = |n: usize| format!("red{}x", " ".repeat(n));
        let given = html(&block("x/y", &long(VALUE_CHARS * 1000), "<p>a</p>"));
        let cut = format!("red{}?", " ".repeat(VALUE_CHARS - 3));
        assert_eq!(given, format!("<p data-fp-link-color=\"{cut}\">a</p>"));
        assert_eq!(ferropress_core::exact_css_color(&cut), None);
        // One as long as is read is as it was written.
        let whole = long(VALUE_CHARS - 4);
        let given = html(&block("x/y", &whole, "<p>a</p>"));
        assert_eq!(given, format!("<p data-fp-link-color=\"{whole}\">a</p>"));
    }

    #[test]
    fn a_background_that_shows_is_one_however_it_is_written() {
        for (attrs, shows) in [
            (r#"{"backgroundColor":"black"}"#, true),
            (r#"{"gradient":"dusk"}"#, true),
            (
                r#"{"style":{"color":{"gradient":"linear-gradient(red,blue)"}}}"#,
                true,
            ),
            (r##"{"style":{"color":{"background":"#000"}}}"##, true),
            (r#"{"style":{"color":{"background":"Transparent"}}}"#, false),
            (r##"{"style":{"color":{"text":"#000"}}}"##, false),
            ("{}", false),
        ] {
            let body = format!("<!-- wp:footnotes {attrs} /-->");
            assert_eq!(parse(&body)[0].has_background(), shows, "{attrs}");
        }
    }

    #[test]
    fn a_value_stays_in_its_attribute_and_out_of_reports() {
        let saved = "<p class=\"x\">a</p>";
        let hostile = html(&block("x/y", r#"red\" onclick=\"x()\"><b\n&é"#, saved));
        assert_eq!(
            hostile,
            "<p data-fp-link-color=\"red? onclick??x()???b??é\" class=\"x\">a</p>"
        );
        assert_eq!(without_link_colors(&hostile), saved);
        assert_eq!(without_link_colors("a \" b"), "a \" b");
    }
}
