//! WordPress forms: which blocks, shortcodes and post types are a form plugin's.
//!
//! A form's plugin draws it when the page is shown, from a definition the export
//! mostly does not hold, so the importer brings no form over: it reports each one
//! it finds as `form_found` (a Warning), saying which plugin made it, its id or
//! title when the source names one, and where it stood, so the author can rebuild
//! it as a Ferropress form (`docs/design/forms.md` §5, `docs/import.md`). Each form
//! is reported once, under that code alone, not under the codes its pieces would
//! otherwise fall under (`shortcode_dropped`, `block_from_html`, …).

/// Form blocks by name, with the plugin that makes them.
const FORM_BLOCKS: [(&str, &str); 7] = [
    ("jetpack/contact-form", JETPACK),
    ("contact-form-7/contact-form-selector", CONTACT_FORM_7),
    ("wpforms/form-selector", "WPForms"),
    ("gravityforms/form", "Gravity Forms"),
    ("ninja-forms/form", "Ninja Forms"),
    ("formidable/simple-form", "Formidable Forms"),
    ("mailchimp-for-wp/form", MC4WP),
];

/// Form shortcodes by name (lowercase), with the plugin that makes them.
const FORM_SHORTCODES: [(&str, &str); 7] = [
    ("contact-form-7", CONTACT_FORM_7),
    ("contact-form", JETPACK),
    ("wpforms", "WPForms"),
    ("gravityform", "Gravity Forms"),
    ("ninja_form", "Ninja Forms"),
    ("formidable", "Formidable Forms"),
    ("mc4wp_form", MC4WP),
];

/// Post types that hold a form plugin's form definitions, with the plugin.
const FORM_POST_TYPES: [(&str, &str); 2] = [
    ("wpcf7_contact_form", CONTACT_FORM_7),
    ("mc4wp-form", MC4WP),
];

const JETPACK: &str = "Jetpack";
const CONTACT_FORM_7: &str = "Contact Form 7";
const MC4WP: &str = "Mailchimp for WordPress";

/// The plugin a form block belongs to, or `None` when `name` is not a form block.
///
/// Besides the blocks listed by name, any block whose name after the namespace is
/// the word `form` or `forms`, alone or first in a dashed or underscored name
/// (`acme/form`, `acme/form-selector`), is a form: its plugin is named by the
/// namespace (WordPress itself for `core/`). A word that merely starts with those letters (`acme/formatted-text`)
/// is not.
pub fn block_plugin(name: &str) -> Option<String> {
    if let Some((_, plugin)) = FORM_BLOCKS.iter().find(|(n, _)| *n == name) {
        return Some((*plugin).to_owned());
    }
    let (namespace, local) = name.split_once('/')?;
    let first = local.split(['-', '_']).next().unwrap_or_default();
    if namespace.is_empty() || !matches!(first, "form" | "forms") {
        return None;
    }
    // WordPress's own (experimental) form blocks are `core/form…`.
    Some(if namespace == "core" {
        "WordPress".to_owned()
    } else {
        format!("the {namespace} plugin")
    })
}

/// The plugin a shortcode (its name, any case) belongs to, when it is a form's.
pub fn shortcode_plugin(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    FORM_SHORTCODES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, plugin)| *plugin)
}

/// The plugin whose form definitions an export's post type holds, when it is one.
pub fn post_type_plugin(post_type: &str) -> Option<&'static str> {
    FORM_POST_TYPES
        .iter()
        .find(|(t, _)| *t == post_type)
        .map(|(_, plugin)| *plugin)
}

/// The words a report uses for a form's id and title, when the source names them:
/// `id "3", "Contact us"`.
pub(crate) fn naming(id: Option<&str>, title: Option<&str>) -> Option<String> {
    let id = id.map(str::trim).filter(|s| !s.is_empty());
    let title = title.map(str::trim).filter(|s| !s.is_empty());
    match (id, title) {
        (Some(id), Some(title)) => Some(format!("id {id:?}, {title:?}")),
        (Some(id), None) => Some(format!("id {id:?}")),
        (None, Some(title)) => Some(format!("{title:?}")),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_and_generic_form_blocks_are_forms() {
        assert_eq!(
            block_plugin("jetpack/contact-form").as_deref(),
            Some(JETPACK)
        );
        assert_eq!(
            block_plugin("formidable/simple-form").as_deref(),
            Some("Formidable Forms")
        );
        assert_eq!(
            block_plugin("acme/form-selector").as_deref(),
            Some("the acme plugin")
        );
        assert_eq!(
            block_plugin("acme/forms").as_deref(),
            Some("the acme plugin")
        );
        assert_eq!(block_plugin("core/form").as_deref(), Some("WordPress"));
        for not_a_form in [
            "acme/formatted-text",
            "core/footnotes",
            "jetpack/field-name",
            "core/paragraph",
            "form",
            "/form",
        ] {
            assert_eq!(block_plugin(not_a_form), None, "{not_a_form}");
        }
    }

    #[test]
    fn shortcodes_and_post_types_name_their_plugin() {
        assert_eq!(shortcode_plugin("Contact-Form-7"), Some(CONTACT_FORM_7));
        assert_eq!(shortcode_plugin("contact-form"), Some(JETPACK));
        assert_eq!(shortcode_plugin("contact-field"), None);
        assert_eq!(post_type_plugin("wpcf7_contact_form"), Some(CONTACT_FORM_7));
        assert_eq!(post_type_plugin("mc4wp-form"), Some(MC4WP));
        assert_eq!(post_type_plugin("post"), None);
    }

    #[test]
    fn naming_says_what_the_source_says() {
        assert_eq!(
            naming(Some("3"), Some("Contact us")).as_deref(),
            Some("id \"3\", \"Contact us\"")
        );
        assert_eq!(naming(Some(" "), None), None);
        assert_eq!(naming(None, Some("Hi")).as_deref(), Some("\"Hi\""));
    }
}
