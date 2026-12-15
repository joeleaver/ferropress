//! Forms in a body: reported as `form_found`, nothing imported ([`crate::forms`]).
//!
//! A form block (and every field block inside it), a form shortcode (and an
//! enclosing one's fields), and a literal `<form>` (and its controls) leave nothing
//! behind; each is one `form_found` finding, numbered in the order the body holds
//! them so the author can tell two forms of one post apart.

use scraper::ElementRef;
use serde_json::Value;

use super::Converter;
use super::gutenberg::GBlock;
use super::shortcodes::Shortcode;
use crate::forms::naming;
use crate::report::{Issue, Level};

/// Block attributes that hold a form plugin's id for its form.
const BLOCK_ID_KEYS: [&str; 4] = ["id", "formId", "formID", "form_id"];
/// Block attributes that hold the form's title.
const BLOCK_TITLE_KEYS: [&str; 2] = ["title", "formTitle"];

impl Converter<'_, '_> {
    /// A form block of `plugin`.
    pub(crate) fn form_block(&mut self, b: &GBlock, plugin: &str) {
        let id = BLOCK_ID_KEYS.iter().find_map(|k| attr_text(b, k));
        let title = BLOCK_TITLE_KEYS.iter().find_map(|k| attr_text(b, k));
        self.form_found(
            Some(plugin),
            naming(id.as_deref(), title.as_deref()),
            b.opener(),
        );
    }

    /// A form shortcode of `plugin`, reported as written (an enclosing one with its
    /// fields, which are the form).
    pub(crate) fn form_shortcode(&mut self, code: &Shortcode, plugin: &str) {
        let naming = naming(code.attr("id"), code.attr("title"));
        self.form_found(Some(plugin), naming, &code.raw);
    }

    /// A `<form>` written in the body's HTML (a classic post, a Custom HTML block,
    /// a plugin block's saved HTML): its plugin, if any, is not named by the markup.
    pub(crate) fn form_element(&mut self, el: ElementRef) {
        let id = el.value().attr("id");
        let title = el
            .value()
            .attr("name")
            .or_else(|| el.value().attr("aria-label"));
        self.form_found(None, naming(id, title), &el.html());
    }

    fn form_found(&mut self, plugin: Option<&str>, naming: Option<String>, detail: &str) {
        self.forms += 1;
        let what = match plugin {
            Some(plugin) => format!("a form made by {plugin}"),
            None => "an HTML form, its plugin unknown".to_owned(),
        };
        let naming = naming.map(|n| format!(" ({n})")).unwrap_or_default();
        self.issue(
            Issue::new(
                Level::Warning,
                crate::report::FORM_FOUND,
                format!(
                    "{what}{naming}, form {} of this body, was not imported: rebuild it as a \
                     Ferropress form",
                    self.forms
                ),
            )
            .with_detail(detail),
        );
    }
}

/// A block attribute as text, from a string or a number.
fn attr_text(b: &GBlock, key: &str) -> Option<String> {
    match b.attrs.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
