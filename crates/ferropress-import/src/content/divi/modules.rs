//! Divi modules → blocks.
//!
//! - **Text** (`et_pb_text`): its HTML, converted as classic content is (shortcodes
//!   expanded, `wpautop`'s paragraphs), its `text_orientation` the alignment of its
//!   paragraphs and headings where their own markup sets none.
//! - **Image** (`et_pb_image`, `et_pb_fullwidth_image`): an image, its `src` resolved
//!   like any upload's, with its `alt`, its link (`url`), and `align="center"`.
//! - **Button** (`et_pb_button`): a button ([`Converter::button`]): `button_text`,
//!   `button_url`, `url_new_window`, `button_alignment`.
//! - **Divider** (`et_pb_divider`): a separator, or with `show_divider="off"` (space
//!   only) a spacer of its `height`.
//! - **Code** (`et_pb_code`, `et_pb_fullwidth_code`): its HTML, converted to blocks as a
//!   Custom HTML block's is (`custom_html_converted`).
//! - **Blurb** (`et_pb_blurb`): its image, its title as a heading (`header_level`, `h4`
//!   by default, linked to its `url`), then its text, aligned as a text module's.
//! - **Contact form, email sign-up**: a form, reported `form_found` like any form
//!   plugin's (`docs/import.md`, *Forms*).
//! - **Anything else** (sliders, tabs, toggles, counters, maps, a blog feed…): reported
//!   by name (`divi_module_dropped`); the modules inside it are converted, or else its
//!   text is kept.

use ferropress_core::{Block, BlockKind, SizeUse};

use super::super::figures::{ImageHint, find_image};
use super::super::html::{Look, Mode};
use super::super::parse::Parsed;
use super::super::shortcodes::Shortcode;
use super::super::{Converter, block};
use super::{Module, Piece, pieces};
use crate::report::{Issue, Level};

/// What Divi calls a form: the modules whose fields are a form's.
const FORMS: [&str; 2] = ["et_pb_contact_form", "et_pb_signup"];

/// `text_orientation` as a text alignment.
fn orientation(m: &Module) -> Option<&'static str> {
    match m.attr("text_orientation")? {
        "left" => Some("left"),
        "center" => Some("center"),
        "right" => Some("right"),
        "justified" | "justify" => Some("justify"),
        _ => None,
    }
}

/// `value` safe inside a double-quoted HTML attribute (character references are left
/// as written: the value is HTML already).
fn attr_html(value: &str) -> String {
    value
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A code module's HTML as Divi saved it: line breaks written as
/// `<!-- [et_pb_line_break_holder] -->`, brackets as `&#91;` / `&#93;`.
fn code_html(content: &str) -> String {
    content
        .replace("<!-- [et_pb_line_break_holder] -->", "\n")
        .replace("&#91;", "[")
        .replace("&#93;", "]")
}

impl Converter<'_, '_> {
    /// A module inside a column (or a fullwidth section).
    pub(super) fn divi_module(&mut self, m: &Module, out: &mut Vec<Block>) {
        let name = m.name.as_str();
        if FORMS.contains(&name) {
            return self.form_shortcode(
                &Shortcode {
                    name: name.to_owned(),
                    attrs: m.attrs.clone(),
                    positional: Vec::new(),
                    content: Some(m.content.clone()),
                    raw: m.raw.clone(),
                },
                "Divi",
            );
        }
        match name {
            "et_pb_text" => {
                self.divi_settings(m, &["text_orientation"]);
                self.divi_text(&m.content, orientation(m), out);
            }
            "et_pb_image" | "et_pb_fullwidth_image" => self.divi_image(m, out),
            "et_pb_button" => {
                self.divi_settings(
                    m,
                    &[
                        "button_text",
                        "button_url",
                        "url_new_window",
                        "button_alignment",
                    ],
                );
                // The label is text as Divi shows it: character references decoded.
                let label = super::super::plain_text(m.attr("button_text").unwrap_or_default());
                if label.is_empty() {
                    return self.divi_empty(m, "button with no label");
                }
                let align = m.attr("button_alignment");
                out.extend(self.button(
                    &label,
                    m.attr("button_url"),
                    m.on("url_new_window"),
                    align,
                    None,
                ));
            }
            "et_pb_divider" => self.divi_divider(m, out),
            "et_pb_code" | "et_pb_fullwidth_code" => {
                self.divi_settings(m, &[]);
                self.issue(Issue::new(
                    Level::Note,
                    "custom_html_converted",
                    "a Divi Code module was converted to blocks (Ferropress content holds no raw HTML)",
                ));
                self.html_into(&code_html(&m.content), out);
            }
            "et_pb_blurb" => self.divi_blurb(m, out),
            _ => self.divi_other(m, out),
        }
    }

    /// A module's HTML, as classic content, its text under `align`.
    fn divi_text(&mut self, html: &str, align: Option<&'static str>, out: &mut Vec<Block>) {
        let (html, codes) = self.expand_shortcodes(html);
        let look = Look { align, size: None };
        out.extend(self.html_blocks_looking(&html, Mode::Autop, &codes, look));
    }

    /// An image module: its `src`, `alt`, link and centring.
    fn divi_image(&mut self, m: &Module, out: &mut Vec<Block>) {
        let center = m.attr("align") == Some("center");
        let mut kept = vec!["src", "alt", "url", "url_new_window"];
        if center || m.attr("align") == Some("left") {
            // `left` is where a module's image sits anyway.
            kept.push("align");
        }
        self.divi_settings(m, &kept);
        if m.attr("src").is_none() {
            return self.divi_empty(m, "image with no picture");
        }
        let link = m.attr("url").and_then(|u| self.link(u));
        self.divi_image_window(m, link.is_some());
        self.divi_picture(m.attr("src"), m.attr("alt"), link, center, out);
    }

    /// Note the new window a module's image opened its link in, when it is `linked`: an
    /// image's link has no such setting.
    fn divi_image_window(&mut self, m: &Module, linked: bool) {
        if linked && m.on("url_new_window") {
            self.image_window_lost(m.attr("url").unwrap_or_default());
        }
    }

    /// A module with nothing to show (`what`): removed, and said so.
    fn divi_empty(&mut self, m: &Module, what: &str) {
        self.issue(
            Issue::new(
                Level::Warning,
                "element_dropped",
                format!("a Divi {what} was removed"),
            )
            .with_detail(&m.opener),
        );
    }

    /// An image from a module's `src`, resolved as an `<img>` in the body would be.
    fn divi_picture(
        &mut self,
        src: Option<&str>,
        alt: Option<&str>,
        link: Option<String>,
        center: bool,
        out: &mut Vec<Block>,
    ) {
        let Some(src) = src else {
            return;
        };
        let html = format!(
            "<img src=\"{}\" alt=\"{}\">",
            attr_html(src),
            attr_html(alt.unwrap_or_default())
        );
        let doc = match self.parse_html(&html) {
            Parsed::Tree(doc) => doc,
            Parsed::Text(text) => return out.extend(text),
        };
        let Some((img, _)) = find_image(doc.root_element()) else {
            return;
        };
        let hint = ImageHint {
            align: center.then(|| "center".to_owned()),
            link,
            ..ImageHint::default()
        };
        let outcome = self.image(img, hint);
        out.extend(outcome.into_blocks());
    }

    /// A divider: a line, or (shown as space only) a spacer.
    fn divi_divider(&mut self, m: &Module, out: &mut Vec<Block>) {
        if m.attr("show_divider") != Some("off") {
            self.divi_settings(m, &["show_divider"]);
            out.push(block(BlockKind::Separator {}));
            return;
        }
        let height = m
            .attr("height")
            .and_then(|h| SizeUse::Height.parse(h).ok())
            .map(|h| h.to_string());
        self.divi_settings(m, &["show_divider", "height"]);
        match height {
            Some(height) => out.push(block(BlockKind::Spacer { height })),
            None => self.issue(
                Issue::new(
                    Level::Note,
                    "layout_setting_dropped",
                    "a Divi divider shown as space, with no height Ferropress can keep, was removed",
                )
                .with_detail(&m.opener),
            ),
        }
    }

    /// A blurb: its image, its title as a heading, its text.
    fn divi_blurb(&mut self, m: &Module, out: &mut Vec<Block>) {
        // An icon in place of the image is design (its `font_icon` is reported).
        self.divi_settings(
            m,
            &[
                "title",
                "url",
                "url_new_window",
                "image",
                "alt",
                "header_level",
                "text_orientation",
                "use_icon",
            ],
        );
        let link = m.attr("url").and_then(|u| self.link(u));
        if !m.on("use_icon") {
            self.divi_image_window(m, link.is_some() && m.attr("image").is_some());
            self.divi_picture(m.attr("image"), m.attr("alt"), link.clone(), false, out);
        }
        let level = m
            .attr("header_level")
            .and_then(|h| h.strip_prefix('h'))
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=6).contains(n))
            .unwrap_or(4);
        let mut html = String::new();
        if let Some(title) = m.attr("title") {
            // The title is HTML, as Divi shows it.
            html = match &link {
                Some(href) => format!(
                    "<h{level}><a href=\"{}\"{}>{title}</a></h{level}>\n\n",
                    attr_html(href),
                    if m.on("url_new_window") {
                        " target=\"_blank\""
                    } else {
                        ""
                    }
                ),
                None => format!("<h{level}>{title}</h{level}>\n\n"),
            };
        }
        html.push_str(&m.content);
        self.divi_text(&html, orientation(m), out);
    }

    /// A module Ferropress has no counterpart for: reported by name; the modules inside
    /// it converted, or else its text kept.
    fn divi_other(&mut self, m: &Module, out: &mut Vec<Block>) {
        let inner = pieces(&m.content);
        let holds_modules = inner.iter().any(|p| matches!(p, Piece::Module(_)));
        let what = if holds_modules {
            "the modules inside it were converted; its own settings were not kept"
        } else if m.content.trim().is_empty() {
            "it was removed (the export holds only its settings)"
        } else {
            "its text was kept; its settings (titles, links, images and the like) were not"
        };
        self.issue(
            Issue::new(
                Level::Warning,
                "divi_module_dropped",
                format!(
                    "the Divi {} module has no Ferropress counterpart: {what}",
                    m.label()
                ),
            )
            .with_detail(&m.opener),
        );
        if holds_modules {
            self.divi_content(&m.content, out);
        } else if !m.content.trim().is_empty() {
            self.divi_text(&m.content, None, out);
        }
    }
}
